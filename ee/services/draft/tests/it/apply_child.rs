//! Apply through the child process: same result as the library, hard limits, and no harm after a failure.
use super::*;
use linchpin_draft_service::apply_child::{CHILD_ARG, CPU_LIMIT_SECONDS, MAX_CHILDREN, MEMORY_LIMIT_BYTES};
use linchpin_draft_service::{AuditAction, AuditResult, DraftContent};
use std::process::{Command, Stdio};
use std::time::{Duration as StdDuration, Instant};

const CHILD: &str = env!("CARGO_BIN_EXE_draft-test-child");

struct Setup {
    tmp: tempfile::TempDir,
    store: Mutex<Store>,
    id: Id,
    current: DraftContent,
}

impl Setup {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = make_store(tmp.path());
        let proc = make_proc(&mut store, OWNER);
        let slug = first_slug(&store);
        let id = make_draft(&mut store, &proc, &slug);
        let current = store.read_draft(&pid(PERSON), &id).unwrap();
        Self { tmp, store: Mutex::new(store), id, current }
    }
    /// Saves another DOCX as the current revision.
    fn save(&mut self, docx: Vec<u8>) {
        let mut store = self.store.lock().unwrap();
        store.save_draft(&pid(PERSON), &self.id, self.current.summary.revision, SaveKind::Manual, docx).unwrap();
        self.current = store.read_draft(&pid(PERSON), &self.id).unwrap();
    }
    /// The link gives the test child its fault.
    fn runner(&self, fault: &str, wall: StdDuration, queue: StdDuration) -> ApplyRunner {
        let program = self.tmp.path().join(fault);
        std::os::unix::fs::symlink(CHILD, &program).unwrap();
        ApplyRunner::new(program, wall, queue)
    }
    fn changed(&self) -> ContentValues {
        let mut proceeding = self.current.proceeding.clone();
        proceeding.insert("court_location".into(), serde_json::json!("Ottawa"));
        ContentValues { proceeding, details: self.current.details.clone(), kept: self.current.kept.clone(), sources: vec![] }
    }
    fn apply(&self, runner: &ApplyRunner) -> Result<u64, Error> {
        runner
            .apply(
                &self.store,
                &pid(PERSON),
                &self.id,
                self.current.summary.revision,
                self.changed(),
                ValuesFrom::Request,
                || Ok(()),
                |()| Ok::<_, Error>(()),
            )
            .map(|(applied, ())| {
                assert_eq!(applied.disconnected, []);
                applied.revision
            })
    }
    fn apply_events(&self) -> Vec<AuditResult> {
        let log = self.store.lock().unwrap().audit_log().unwrap();
        log.events.into_iter().filter(|e| e.action == AuditAction::Apply).map(|e| e.result).collect()
    }
    /// The failed Apply changed no draft file, and the next Apply works.
    fn assert_unharmed(&self, fault: &str) {
        {
            let store = self.store.lock().unwrap();
            let now = store.read_draft(&pid(PERSON), &self.id).unwrap();
            assert_eq!(now.summary.revision, self.current.summary.revision, "{fault}");
            assert_eq!(now.docx, self.current.docx, "{fault}");
            assert_eq!(now.proceeding, self.current.proceeding, "{fault}");
            let versions = now.summary.version_count;
            let files = std::fs::read_dir(self.tmp.path().join("state/contents")).unwrap().count();
            assert_eq!(files, versions + 1, "{fault}: no new content file");
        }
        assert_eq!(
            self.store.lock().unwrap().save_draft(&pid(PERSON), &self.id, self.current.summary.revision, SaveKind::Manual, good_docx()),
            Ok(self.current.summary.revision + 1)
        );
    }
    fn started(&self) -> usize {
        std::fs::read_dir(self.tmp.path()).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("slow.started-")).count()
    }
    fn wait_started(&self, count: usize) {
        let limit = Instant::now() + StdDuration::from_secs(60);
        while self.started() < count {
            assert!(Instant::now() < limit, "children did not start");
            std::thread::sleep(StdDuration::from_millis(5));
        }
    }
    fn go(&self) {
        std::fs::write(self.tmp.path().join("slow.go"), "").unwrap();
    }
}

const LONG: StdDuration = StdDuration::from_secs(120);

fn too_complex() -> Result<u64, Error> {
    Err(Error::Refused { code: "too_complex", at: "file".into() })
}

#[test]
fn child_gives_the_same_bytes_as_the_library() {
    let s = Setup::new();
    let values = s.changed();
    let contract = linchpin_draft_contract::Contract::load().unwrap();
    let document = {
        let store = s.store.lock().unwrap();
        store.release().document(&s.current.summary.template_slug, s.current.summary.template_version).unwrap().clone()
    };
    let old = contract.resolve(&document.template, &s.current.proceeding, &s.current.details, &s.current.kept).unwrap();
    let new = contract.resolve(&document.template, &values.proceeding, &values.details, &values.kept).unwrap();
    let input = linchpin_draft_document::Input { contract: &contract, document: &document, values: &old };
    let expected = linchpin_draft_document::apply(&s.current.docx, &input, &new).unwrap().docx;
    assert_ne!(expected, s.current.docx);

    assert_eq!(s.apply(&runner()), Ok(2));
    assert_eq!(s.store.lock().unwrap().read_draft(&pid(PERSON), &s.id).unwrap().docx, expected);
    assert_eq!(s.apply_events(), [AuditResult::Started, AuditResult::Committing, AuditResult::Ok]);
}

#[test]
fn a_failed_child_changes_nothing_and_the_store_stays_usable() {
    let short = StdDuration::from_secs(1);
    let refused = |code, at: &str| Error::Refused { code, at: at.into() };
    for (fault, wall, expected) in [
        ("hang", short, Error::Unavailable),
        ("linger", short, Error::Unavailable),
        ("panic", LONG, Error::Unavailable),
        ("late_failure", LONG, Error::Unavailable),
        ("empty", LONG, Error::Unavailable),
        ("garbage", LONG, Error::Unavailable),
        ("short_list", LONG, Error::Unavailable),
        ("unsafe_list", LONG, Error::Unavailable),
        ("unknown_code", LONG, Error::Unavailable),
        ("unsafe_at", LONG, Error::Unavailable),
        ("garbage_document", LONG, refused("not_zip", "file")),
        ("flood", LONG, refused("too_large", "file")),
        ("abort", LONG, refused("too_complex", "file")),
        ("cpu", LONG, refused("too_complex", "file")),
    ] {
        let mut s = Setup::new();
        // More than a pipe holds, so that a child that does not read blocks the write.
        let padding: String = (0..40_000u32).map(|i| format!("{:08x}", i.wrapping_mul(2_654_435_761))).collect();
        s.save(memory::append_body(&s.current.docx, &format!("<w:p><w:r><w:t>{padding}</w:t></w:r></w:p>"), Vec::new()));
        assert!(s.current.docx.len() > 100_000);
        let runner = s.runner(fault, wall, LONG);
        let start = Instant::now();
        assert_eq!(s.apply(&runner), Err(expected.clone()), "{fault}");
        assert!(start.elapsed() < StdDuration::from_secs(60), "{fault}");
        if fault == "hang" {
            let child = std::fs::read_to_string(s.tmp.path().join("hang.pid")).unwrap();
            assert!(!Path::new("/proc").join(child).exists(), "killed and reaped");
        }
        let last = if expected == Error::Unavailable { AuditResult::Unavailable } else { AuditResult::Refused };
        assert_eq!(s.apply_events(), [AuditResult::Started, last], "{fault}");
        s.assert_unharmed(fault);
    }
}

#[test]
fn a_missing_program_is_unavailable() {
    let s = Setup::new();
    let runner = ApplyRunner::new(s.tmp.path().join("absent"), LONG, LONG);
    assert_eq!(s.apply(&runner), Err(Error::Unavailable));
    assert_eq!(s.apply_events(), [AuditResult::Started, AuditResult::Unavailable]);
    s.assert_unharmed("absent");
}

#[test]
fn child_has_no_environment_and_no_inherited_files() {
    let s = Setup::new();
    assert!(std::env::vars_os().count() > 0);
    assert_eq!(s.apply(&s.runner("probe", LONG, LONG)), Err(Error::Unavailable));
    assert_eq!(std::fs::read_to_string(s.tmp.path().join("probe.report")).unwrap(), "env=0 fds=3 cwd=/");
}

#[test]
fn child_refuses_to_run_with_an_inherited_file() {
    for (command, code) in [("exec \"$0\" \"$1\"", "R"), ("exec 7</dev/null; exec \"$0\" \"$1\"", "")] {
        let s = Setup::new();
        // A complete input with an unknown template, so that a child that runs gives a refusal.
        let values = serde_json::json!({"proceeding": {}, "details": {}, "kept": []});
        let header =
            serde_json::to_vec(&serde_json::json!({"template_slug": "x", "template_version": 1, "layout": {}, "saved": values, "values": values}))
                .unwrap();
        let input = s.tmp.path().join("input");
        std::fs::write(&input, [&(header.len() as u32).to_le_bytes()[..], &header].concat()).unwrap();
        let output = Command::new("/bin/sh").args(["-c", command, CHILD, CHILD_ARG]).stdin(std::fs::File::open(input).unwrap()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout).get(..1).unwrap_or(""), code);
        assert_eq!(output.status.success(), code == "R");
    }
}

#[test]
fn child_sets_its_limits_before_it_reads_input() {
    let mut child = Command::new(CHILD).arg(CHILD_ARG).env_clear().stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let end = Instant::now() + StdDuration::from_secs(30);
    let wanted = [
        ("Max core file size", "0", "0"),
        ("Max address space", &*MEMORY_LIMIT_BYTES.to_string(), &*MEMORY_LIMIT_BYTES.to_string()),
        ("Max cpu time", &*CPU_LIMIT_SECONDS.to_string(), &*(CPU_LIMIT_SECONDS + 1).to_string()),
        ("Max open files", "3", "3"),
    ];
    // No byte was sent, so the child waits for its input when the limits are there.
    let missing = loop {
        let limits = std::fs::read_to_string(format!("/proc/{}/limits", child.id())).unwrap();
        let missing: Vec<_> = wanted
            .iter()
            .filter(|(name, soft, hard)| {
                let line = limits.lines().find_map(|l| l.strip_prefix(name)).unwrap();
                !line.split_whitespace().take(2).eq([*soft, *hard])
            })
            .map(|w| w.0)
            .collect();
        if missing.is_empty() || Instant::now() > end {
            break missing;
        }
        std::thread::sleep(StdDuration::from_millis(5));
    };
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success(), "no input is a failure");
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn hostile_files_are_too_complex() {
    for case in ["link_field_runs", "style_name_symbols"] {
        let mut s = Setup::new();
        s.save(memory::stress_docx(&s.current, case));
        let start = Instant::now();
        assert_eq!(s.apply(&runner()), too_complex(), "{case}");
        println!("{case}: refused after {:?}", start.elapsed());
        assert_eq!(s.apply_events(), [AuditResult::Started, AuditResult::Refused]);
        s.assert_unharmed(case);
    }
}

#[test]
fn a_200_page_document_passes() {
    let mut s = Setup::new();
    s.save(memory::stress_docx(&s.current, "200_pages"));
    let start = Instant::now();
    assert_eq!(s.apply(&runner()), Ok(3));
    println!("200_pages: {:?}", start.elapsed());
}

#[test]
fn at_most_two_children_run_and_the_next_waits_a_short_time() {
    let s = Setup::new();
    let runner = s.runner("slow", LONG, StdDuration::from_millis(300));
    std::thread::scope(|scope| {
        let first: Vec<_> = (0..MAX_CHILDREN).map(|_| scope.spawn(|| s.apply(&runner))).collect();
        s.wait_started(MAX_CHILDREN);
        let start = Instant::now();
        assert_eq!(s.apply(&runner), Err(Error::Unavailable));
        assert!(start.elapsed() >= StdDuration::from_millis(300));
        assert_eq!(s.started(), MAX_CHILDREN);
        assert_eq!(s.apply_events(), [AuditResult::Started; MAX_CHILDREN], "a refused wait did not touch the store");
        s.go();
        let mut results: Vec<_> = first.into_iter().map(|t| t.join().unwrap()).collect();
        results.sort_by_key(Result::is_err);
        assert_eq!(results, [Ok(2), Err(Error::Conflict)], "both had revision 1");
    });
    // The places are free again.
    assert_eq!(s.apply(&runner), Err(Error::Conflict));
}

#[test]
fn a_change_during_the_run_wins() {
    for delete in [false, true] {
        let s = Setup::new();
        let runner = s.runner("slow", LONG, LONG);
        std::thread::scope(|scope| {
            let apply = scope.spawn(|| s.apply(&runner));
            s.wait_started(1);
            {
                // The store is free while the child runs.
                let mut store = s.store.try_lock().unwrap();
                if delete {
                    store.delete_draft(&pid(PERSON), &s.id).unwrap();
                } else {
                    store.save_draft(&pid(PERSON), &s.id, 1, SaveKind::Manual, good_docx()).unwrap();
                }
            }
            s.go();
            let (error, last) = if delete { (Error::NotFound, AuditResult::NotFound) } else { (Error::Conflict, AuditResult::Conflict) };
            assert_eq!(apply.join().unwrap(), Err(error));
            assert_eq!(s.apply_events(), [AuditResult::Started, last]);
        });
        let mut store = s.store.lock().unwrap();
        if delete {
            store.recover_draft(&pid(PERSON), &s.id).unwrap();
        }
        let docx = store.read_draft(&pid(PERSON), &s.id).unwrap().docx;
        assert_eq!(docx, if delete { s.current.docx.clone() } else { good_docx() });
    }
}

/// The decision to change the draft comes after the child, so it can be a refusal.
#[test]
fn a_refusal_after_the_child_changes_nothing_and_ends_the_audit_record() {
    let s = Setup::new();
    let apply = |permit: Result<(), Error>, valid: Result<(), Error>| {
        runner().apply(&s.store, &pid(PERSON), &s.id, s.current.summary.revision, s.changed(), ValuesFrom::Request, || permit, |()| valid)
    };
    assert_eq!(apply(Err(Error::NotFound), Ok(())), Err(Error::NotFound));
    s.assert_unharmed("permit");
    let s = Setup::new();
    let refused = runner().apply(
        &s.store,
        &pid(PERSON),
        &s.id,
        s.current.summary.revision,
        s.changed(),
        ValuesFrom::Request,
        || Ok(()),
        |()| Err::<(), _>(Error::Conflict),
    );
    assert_eq!(refused, Err(Error::Conflict));
    assert_eq!(s.apply_events(), [AuditResult::Started, AuditResult::Unavailable]);
    s.assert_unharmed("valid");
}
