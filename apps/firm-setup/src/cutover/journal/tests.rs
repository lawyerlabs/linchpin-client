use super::*;
use crate::cutover::Inputs;

fn binding() -> Binding {
    Binding { target: "fixture-target".into(), generation: 1 }
}

fn begin(directory: &Path, intent: Intent) -> Result<Attempt, Error> {
    begin_bound(directory, binding(), intent)
}

fn intent() -> Intent {
    Intent {
        inputs: Inputs { approved_prepared_release: "candidate-1".into(), previous_verified_identity: "previous-1".into() },
        verified_backup: "backup-1".into(),
    }
}

#[test]
fn durable_outcomes_and_pending_survive_reopen() {
    for terminal in [Terminal::Succeeded, Terminal::VerifiedRollback, Terminal::ManualRecovery] {
        let root = tempfile::tempdir().unwrap();
        let attempt = begin(root.path(), intent()).unwrap();
        assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
        attempt.finish(terminal).unwrap();
        assert_eq!(status(root.path()).unwrap(), Status::Terminal { binding: binding(), intent: intent(), outcome: terminal });
    }
}

#[test]
fn abandoned_or_simultaneous_writers_are_fenced() {
    let root = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            barrier.wait();
            begin(root.path(), intent())
        });
        let b = scope.spawn(|| {
            barrier.wait();
            begin(root.path(), intent())
        });
        let results = [a.join().unwrap(), b.join().unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(results.iter().filter(|r| matches!(r, Err(Error::Busy))).count(), 1);
    });
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path(), intent()), Err(Error::Busy)));
}

#[test]
fn invalid_input_and_foreign_records_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    let mut invalid = intent();
    invalid.verified_backup = "x".repeat(129);
    assert!(matches!(begin(root.path(), invalid), Err(Error::InvalidIntent)));
    for bytes in [
        b"{\"format\":2}".to_vec(),
        br#"{"format":1,"candidate":"c","previous":"p","backup":"b"}"#.to_vec(),
        br#"{"format":1,"candidate":"c","previous":"p","backup":"b","outcome":null,"extra":0}"#.to_vec(),
        br#"{"format":1,"candidate":"c","previous":"p","backup":"b","outcome":"Unknown"}"#.to_vec(),
        vec![b'x'; 4097],
    ] {
        fs::write(root.path().join(RECORD), &bytes).unwrap();
        assert_eq!(status(root.path()), Err(Error::Corrupt));
    }
}

#[test]
fn changed_record_and_failed_marker_removal_never_report_success() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path(), intent()).unwrap();
    fs::write(root.path().join(RECORD), b"foreign").unwrap();
    assert_eq!(attempt.finish(Terminal::Succeeded), Err(Error::Corrupt));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path(), intent()).unwrap();
    fs::remove_file(root.path().join(LOCK)).unwrap();
    fs::create_dir(root.path().join(LOCK)).unwrap();
    assert_eq!(attempt.finish(Terminal::Succeeded), Err(Error::Uncertain));
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
}

#[test]
fn manual_recovery_blocks_another_attempt() {
    let root = tempfile::tempdir().unwrap();
    begin(root.path(), intent()).unwrap().finish(Terminal::ManualRecovery).unwrap();
    assert!(matches!(begin(root.path(), intent()), Err(Error::Interrupted)));
    assert_eq!(status(root.path()).unwrap(), Status::Terminal { binding: binding(), intent: intent(), outcome: Terminal::ManualRecovery });
}

#[test]
fn terminal_sync_failure_never_releases_the_marker() {
    let root = tempfile::tempdir().unwrap();
    let attempt = begin(root.path(), intent()).unwrap();
    assert_eq!(
        attempt.finish_with_sync(Terminal::Succeeded, |path| {
            assert_eq!(read_record(path).unwrap().unwrap().outcome, Some(Terminal::Succeeded));
            assert!(marker_exists(path).unwrap());
            Err(Error::Uncertain)
        }),
        Err(Error::Uncertain)
    );
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path(), intent()), Err(Error::Busy)));
}

#[test]
fn reader_and_second_writer_cannot_observe_during_terminal_sync() {
    let root = tempfile::tempdir().unwrap();
    begin(root.path(), intent())
        .unwrap()
        .finish_with_sync(Terminal::VerifiedRollback, |path| {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    assert_eq!(status(path).unwrap(), Status::Interrupted);
                    assert!(matches!(begin(path, intent()), Err(Error::Busy)));
                });
            });
            sync_directory(path)
        })
        .unwrap();
    assert_eq!(status(root.path()).unwrap(), Status::Terminal { binding: binding(), intent: intent(), outcome: Terminal::VerifiedRollback });
}

#[test]
fn pending_without_marker_still_requires_investigation() {
    let root = tempfile::tempdir().unwrap();
    drop(begin(root.path(), intent()).unwrap());
    fs::remove_file(root.path().join(LOCK)).unwrap();
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path(), intent()), Err(Error::Interrupted)));
}

#[test]
fn marker_without_record_is_fenced_not_empty() {
    // A crash between the durable intent marker (marker sync plus directory sync)
    // and the record rename leaves the marker with no record on disk. Observation
    // must fail closed as Interrupted and a new attempt must be fenced, never Empty
    // or a free retry, which would let the intent be replayed.
    let root = tempfile::tempdir().unwrap();
    drop(begin(root.path(), intent()).unwrap());
    fs::remove_file(root.path().join(RECORD)).unwrap();
    // A crash mid-write also leaves an unrenamed temporary beside the record.
    fs::write(root.path().join(".tmp-abandoned"), b"partial").unwrap();
    assert_eq!(status(root.path()).unwrap(), Status::Interrupted);
    assert!(matches!(begin(root.path(), intent()), Err(Error::Busy)));
}

#[test]
fn terminal_binding_requires_a_strictly_later_generation_of_the_same_target() {
    // Only some terminal outcomes reopen. Completed and verified-rollback attempts
    // must reject the same or an earlier generation, and another target, so a
    // trusted recovery cannot replay an intent or downgrade the installation.
    for terminal in [Terminal::Succeeded, Terminal::VerifiedRollback] {
        let root = tempfile::tempdir().unwrap();
        begin(root.path(), intent()).unwrap().finish(terminal).unwrap();
        // A non-positive generation is not a valid binding at all.
        assert!(matches!(begin_bound(root.path(), Binding { target: "fixture-target".into(), generation: 0 }, intent()), Err(Error::InvalidIntent)));
        // The same generation can never re-enter, and neither can another target.
        assert!(matches!(
            begin_bound(root.path(), Binding { target: "fixture-target".into(), generation: 1 }, intent()),
            Err(Error::ApprovalConflict)
        ));
        assert!(matches!(begin_bound(root.path(), Binding { target: "other-target".into(), generation: 2 }, intent()), Err(Error::ApprovalConflict)));
        // Only a strictly later generation of the same target proceeds.
        assert!(begin_bound(root.path(), Binding { target: "fixture-target".into(), generation: 2 }, intent()).is_ok());
    }
}
