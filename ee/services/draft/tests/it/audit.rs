//! Synthetic events and byte damage are generated here; no external fixtures.

use std::io::Write as _;
use std::sync::Arc;

use chrono::Utc;
use linchpin_draft_service::audit::{AuditWriter, MAX_AUDIT_FRAME_BYTES};
use linchpin_draft_service::{AuditAction, AuditEvent, AuditKind, AuditResult, Error, Id};
use linchpin_sealed_store::Cipher;

fn event(result: AuditResult) -> AuditEvent {
    AuditEvent {
        person: Id::parse("cccccccccccccccccccccccccccccccc").unwrap(),
        at: Utc::now(),
        action: AuditAction::Save,
        kind: AuditKind::Draft,
        record_id: Id::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
        result,
    }
}

fn writer(path: &std::path::Path) -> AuditWriter {
    AuditWriter::new(path.to_path_buf(), Cipher::new(&[17; 32]))
}

#[test]
fn open_starts_new_segment_lazily_and_frames_survive_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    let first = event(AuditResult::Started);
    let second = event(AuditResult::Ok);
    a.append(&first).unwrap();
    a.append(&second).unwrap();
    let original = std::fs::read(tmp.path().join("0000000001.log")).unwrap();
    drop(a);
    let b = writer(tmp.path());
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    assert_eq!(b.read_all().unwrap(), vec![first.clone(), second.clone()]);
    let third = event(AuditResult::Conflict);
    b.append(&third).unwrap();
    assert!(tmp.path().join("0000000002.log").exists());
    assert_eq!(std::fs::read(tmp.path().join("0000000001.log")).unwrap(), original);
    assert_eq!(b.read_all().unwrap(), vec![first, second, third]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(tmp.path().join("0000000002.log")).unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn failed_append_abandons_partial_tail_and_rolls_segment() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    let first = event(AuditResult::Started);
    a.append(&first).unwrap();
    a.set_fault(Some("append_partial")).unwrap();
    assert_eq!(a.append(&event(AuditResult::Ok)), Err(Error::Unavailable));
    assert_eq!(a.read_all().unwrap(), vec![first.clone()]);
    let next = event(AuditResult::Conflict);
    a.append(&next).unwrap();
    assert_eq!(a.read_all().unwrap(), vec![first, next]);
    assert!(tmp.path().join("0000000002.log").exists());
}

#[test]
fn short_tail_is_accepted_but_complete_damaged_frame_is_reported() {
    for tail in [vec![0, 0], vec![0, 0, 0, 100, 1, 2, 3]] {
        let tmp = tempfile::tempdir().unwrap();
        let a = writer(tmp.path());
        let good = event(AuditResult::Started);
        a.append(&good).unwrap();
        let path = tmp.path().join("0000000001.log");
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&tail).unwrap();
        assert_eq!(a.read_all().unwrap(), vec![good]);
    }
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    a.append(&event(AuditResult::Started)).unwrap();
    a.append(&event(AuditResult::Ok)).unwrap();
    let path = tmp.path().join("0000000001.log");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[20] ^= 1;
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(a.read_all(), Err(Error::Damaged));
}

#[test]
fn frames_are_bound_to_segment_and_index() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    a.append(&event(AuditResult::Started)).unwrap();
    a.append(&event(AuditResult::Ok)).unwrap();
    let path = tmp.path().join("0000000001.log");
    let bytes = std::fs::read(&path).unwrap();
    let first_end = 4 + u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    let swapped = [&bytes[first_end..], &bytes[..first_end]].concat();
    std::fs::write(&path, swapped).unwrap();
    assert_eq!(a.read_all(), Err(Error::Damaged));
    std::fs::write(&path, bytes).unwrap();
    std::fs::rename(path, tmp.path().join("0000000002.log")).unwrap();
    assert_eq!(a.read_all(), Err(Error::Damaged));
}

#[test]
fn declared_frame_length_is_capped_before_allocation() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    let size = (MAX_AUDIT_FRAME_BYTES as u32 + 1).to_be_bytes();
    std::fs::write(tmp.path().join("0000000001.log"), size).unwrap();
    assert_eq!(a.read_all(), Err(Error::Damaged));
}

#[test]
fn started_and_final_faults_are_independent_and_one_shot() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    a.set_fault(Some("started")).unwrap();
    assert_eq!(a.append(&event(AuditResult::Started)), Err(Error::Unavailable));
    a.append(&event(AuditResult::Started)).unwrap();
    a.set_fault(Some("final")).unwrap();
    assert_eq!(a.append(&event(AuditResult::Ok)), Err(Error::Unavailable));
    a.append(&event(AuditResult::Conflict)).unwrap();
    let events = a.read_all().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].result, AuditResult::Started);
    assert_eq!(events[1].result, AuditResult::Conflict);
}

#[test]
fn concurrent_reads_never_observe_partial_appends() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Arc::new(writer(tmp.path()));
    std::thread::scope(|scope| {
        let append = a.clone();
        scope.spawn(move || {
            for _ in 0..50 {
                append.append(&event(AuditResult::Ok)).unwrap();
            }
        });
        for _ in 0..3 {
            let read = a.clone();
            scope.spawn(move || {
                let mut previous = 0;
                for _ in 0..50 {
                    let n = read.read_all().unwrap().len();
                    assert!(n >= previous);
                    previous = n;
                }
            });
        }
    });
    assert_eq!(a.read_all().unwrap().len(), 50);
}

#[test]
fn failed_sync_keeps_readable_evidence_and_rolls_before_next_append() {
    let tmp = tempfile::tempdir().unwrap();
    let a = writer(tmp.path());
    let first = event(AuditResult::Started);
    let uncertain = event(AuditResult::Ok);
    a.append(&first).unwrap();
    a.set_fault(Some("sync")).unwrap();
    assert_eq!(a.append(&uncertain), Err(Error::Unavailable));
    // The append may already be visible, even though its durability failed.
    assert_eq!(a.read_all().unwrap(), vec![first.clone(), uncertain.clone()]);
    let next = event(AuditResult::Conflict);
    a.append(&next).unwrap();
    assert_eq!(a.read_all().unwrap(), vec![first, uncertain, next]);
    assert!(tmp.path().join("0000000002.log").exists());
}
