use super::*;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

struct Script {
    path: PathBuf,
    _directory: tempfile::TempDir,
}
impl Script {
    fn new(body: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("fixture.sh");
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        writeln!(file, "#!/bin/sh\n{body}").unwrap();
        file.set_permissions(fs::Permissions::from_mode(0o700)).unwrap();
        Self { path, _directory: root }
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}
const EVIDENCE: &str = "00112233445566778899aabbccddeeff 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

#[test]
fn opaque_id_preserves_the_exact_inspected_evidence() {
    let parsed = evidence(format!("inspected {EVIDENCE}").as_bytes(), b"inspected").unwrap();
    let (attempt, backup) = parsed.identifiers();
    let (expected_attempt, digest) = EVIDENCE.split_once(' ').unwrap();
    assert_eq!(attempt, expected_attempt);
    assert_eq!(backup, format!("{expected_attempt}{digest}"));
    assert!(backup.bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn matching_attempt_is_restored_once() {
    let script = Script::new(&format!(
        "read a; [ \"$a\" = inspect ] || exit 1; echo 'inspected {EVIDENCE}'; read a; [ \"$a\" = restore ] || exit 1; echo 'restored {EVIDENCE}'; read a; [ \"$a\" = close ] || exit 1; echo closed"
    ));
    let mut fixture = Fixture::start(&script.path).unwrap();
    let first = fixture.inspect(deadline()).unwrap();
    assert_eq!(fixture.restore(deadline()).unwrap(), first);
    assert!(fixture.child.try_wait().unwrap().is_some());
    assert!(fixture.restore(deadline()).is_err());
}

#[test]
fn rejects_bad_or_changed_evidence_and_output() {
    for reply in [
        "error".to_owned(),
        "restored 00 00".to_owned(),
        format!("restored {EVIDENCE} extra"),
        format!("restored {}", EVIDENCE.replace("001122", "ff1122")),
    ] {
        let script = Script::new(&format!("read a; echo 'inspected {EVIDENCE}'; read a; echo '{reply}'"));
        let mut fixture = Fixture::start(&script.path).unwrap();
        fixture.inspect(deadline()).unwrap();
        assert!(fixture.restore(deadline()).is_err(), "accepted {reply}");
    }
    let script = Script::new(&format!("read a; echo 'inspected {EVIDENCE}'; read a; echo 'restored {EVIDENCE}'; read a; printf 'closed\\nnoise\\n'"));
    let mut fixture = Fixture::start(&script.path).unwrap();
    fixture.inspect(deadline()).unwrap();
    assert!(fixture.restore(deadline()).is_err());
}

#[test]
fn delayed_inspect_reply_cannot_substitute_for_restore() {
    let script = Script::new(&format!(
        "read a; echo 'inspected {EVIDENCE}'; read a; [ \"$a\" = restore ] || exit 1; echo 'inspected {EVIDENCE}'; read a; echo closed"
    ));
    let mut fixture = Fixture::start(&script.path).unwrap();
    fixture.inspect(deadline()).unwrap();
    assert_eq!(fixture.restore(deadline()).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn start_retries_a_transiently_busy_fixture_executable() {
    let script = Script::new("read a; exec /bin/sleep 5");
    // A live writer makes the exec target busy: exec fails ETXTBSY while the file
    // is open for writing anywhere. Release it shortly, exactly as a racing fork's
    // inherited descriptor would once that child execs, and require start to retry.
    let hold = fs::OpenOptions::new().write(true).open(&script.path).unwrap();
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        drop(hold);
    });
    let fixture = Fixture::start(&script.path).expect("start must retry past a transient ETXTBSY");
    drop(fixture);
    releaser.join().unwrap();
}

#[test]
fn rejects_short_late_and_repeated_operations() {
    let script = Script::new("read a; printf 'inspected short'; exit 0");
    assert!(Fixture::start(&script.path).unwrap().inspect(deadline()).is_err());
    let script = Script::new("read a; exec /bin/sleep 5");
    let mut fixture = Fixture::start(&script.path).unwrap();
    let scratch = fixture._scratch.path().to_owned();
    assert_eq!(fixture.inspect(Instant::now() + Duration::from_millis(30)).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(fixture.inspect(deadline()).is_err());
    drop(fixture);
    assert!(!scratch.exists());
    let script = Script::new(&format!("read a; echo 'inspected {EVIDENCE}'; read a"));
    let mut fixture = Fixture::start(&script.path).unwrap();
    fixture.inspect(deadline()).unwrap();
    assert!(fixture.inspect(deadline()).is_err());
    assert!(fixture.restore(deadline()).is_err());
}

#[test]
#[ignore = "needs the Go backup fixture; .github/workflows/apps.yml builds it"]
fn go_fixture_child_restores_the_inspected_archive() {
    let binary = std::env::var_os("LINCHPIN_CUTOVER_BACKUP_TEST_BINARY").expect("set LINCHPIN_CUTOVER_BACKUP_TEST_BINARY");
    // The real child encrypts and restores an archive, which can take seconds on a busy machine.
    let deadline = || Instant::now() + Duration::from_secs(60);
    let mut fixture = Fixture::start(Path::new(&binary)).unwrap();
    let first = fixture.inspect(deadline()).unwrap();
    assert_eq!(fixture.restore(deadline()).unwrap(), first);
}
