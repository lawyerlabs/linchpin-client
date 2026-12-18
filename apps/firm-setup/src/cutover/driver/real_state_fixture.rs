//! Opt-in synthetic service-state rehearsal; not an installer runtime adapter.
use super::{backup_fixture::Wire, *};
use crate::cutover::Inputs;
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Fixture {
    child: Child,
    wire: Wire,
    binding: Binding,
    intent: Intent,
    calls: Vec<&'static str>,
    interrupt_after_apply: bool,
    finished: bool,
}

impl Fixture {
    fn exchange(&mut self, command: &[u8], expected: &[u8], deadline: Instant) -> io::Result<()> {
        if self.wire.exchange(command, deadline)? == expected { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
    }

    fn check(&self, binding: &Binding, intent: &Intent) -> io::Result<()> {
        if binding == &self.binding && intent == &self.intent { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
    }

    fn finish(&mut self) -> io::Result<()> {
        self.exchange(b"CLOSE\n", b"CLOSED", Instant::now() + Duration::from_secs(3))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = self.child.try_wait()? {
                self.finished = true;
                return if status.success() { Ok(()) } else { Err(io::ErrorKind::Other.into()) };
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Effects for Fixture {
    type Error = io::Error;

    fn apply(&mut self, binding: &Binding, intent: &Intent) -> io::Result<()> {
        self.check(binding, intent)?;
        self.calls.push("apply");
        self.exchange(b"APPLY\n", b"APPLIED", Instant::now() + Duration::from_secs(30))?;
        if self.interrupt_after_apply {
            std::process::exit(73);
        }
        Ok(())
    }

    fn new_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> io::Result<bool> {
        self.check(binding, intent)?;
        self.calls.push("candidate health");
        self.exchange(b"CHECK\n", b"UNHEALTHY", deadline)?;
        Ok(false)
    }

    fn rollback(&mut self, binding: &Binding, intent: &Intent) -> io::Result<()> {
        self.check(binding, intent)?;
        self.calls.push("restore");
        self.exchange(b"ROLLBACK\n", b"RESTORED", Instant::now() + Duration::from_secs(45))
    }

    fn previous_health(&mut self, binding: &Binding, intent: &Intent, deadline: Instant) -> io::Result<bool> {
        self.check(binding, intent)?;
        self.calls.push("previous health");
        self.exchange(b"VERIFY\n", b"HEALTHY", deadline)?;
        Ok(true)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let _ = self.wire.exchange(b"CLOSE\n", Instant::now() + Duration::from_secs(3));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn retained_real_service_state_is_restored_by_the_fixture_driver() {
    if std::env::var("LINCHPIN_REAL_STATE_REHEARSAL").as_deref() != Ok("yes") {
        eprintln!("real service-state rehearsal not run: LINCHPIN_REAL_STATE_REHEARSAL=yes is required");
        return;
    }
    assert_eq!(std::process::id(), 1, "rehearsal must run as the disposable container's init process");
    assert!(Path::new("/.dockerenv").is_file());
    let phase = std::env::var("LINCHPIN_INTERRUPT_PHASE").unwrap_or_default();
    if phase == "observe" {
        observe_interruption();
        return;
    }
    assert!(phase.is_empty() || phase == "interrupt", "unknown interruption phase");
    let root = PathBuf::from(std::env::var_os("LINCHPIN_REHEARSAL_ROOT").expect("trusted absolute rehearsal root required"));
    assert!(root.is_absolute());
    let script = root.join("deploy/firm/rehearsal/service_state.py");
    let python = std::env::var_os("LINCHPIN_REHEARSAL_PYTHON").expect("trusted absolute Python path required");
    assert!(Path::new(&python).is_absolute());
    let (parent, child_socket) = UnixStream::pair().unwrap();
    parent.set_nonblocking(true).unwrap();
    let input = child_socket.try_clone().unwrap();
    let mut command = Command::new(python);
    command
        .arg(script)
        .current_dir(&root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LINCHPIN_DRIVER_PROTOCOL", "yes")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONSAFEPATH", "1");
    for key in
        ["LINCHPIN_TEST_BIN_DIR", "LINCHPIN_TEST_ROOT_PARENT", "LINCHPIN_SERVICE_AGE_BINARY", "LINCHPIN_CUSTODY_RECIPIENT", "LINCHPIN_CUSTODY_SOCKET"]
    {
        let value = std::env::var_os(key).expect("trusted absolute fixture input required");
        assert!(Path::new(&value).is_absolute());
        command.env(key, value);
    }
    let child =
        command.stdin(Stdio::from(OwnedFd::from(input))).stdout(Stdio::from(OwnedFd::from(child_socket))).stderr(Stdio::null()).spawn().unwrap();
    drop(command);
    let binding = Binding { target: "synthetic-service-state".into(), generation: 1 };
    let mut fixture = Fixture {
        child,
        wire: Wire(parent),
        binding: binding.clone(),
        intent: Intent {
            inputs: Inputs { approved_prepared_release: "synthetic-candidate".into(), previous_verified_identity: "synthetic-previous".into() },
            verified_backup: String::new(),
        },
        calls: Vec::new(),
        interrupt_after_apply: phase == "interrupt",
        finished: false,
    };
    let ready = fixture.wire.exchange(b"PREPARE\n", Instant::now() + Duration::from_secs(90)).unwrap();
    let digest = std::str::from_utf8(ready.strip_prefix(b"READY ").unwrap()).unwrap();
    assert!(digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
    let intent = Intent {
        inputs: Inputs { approved_prepared_release: "synthetic-candidate".into(), previous_verified_identity: "synthetic-previous".into() },
        verified_backup: digest.to_owned(),
    };
    fixture.intent = intent.clone();
    let journal = tempfile::tempdir().unwrap();
    let journal_path = std::env::var_os("LINCHPIN_REHEARSAL_JOURNAL_DIR").map(PathBuf::from).unwrap_or_else(|| journal.path().to_owned());
    assert!(journal_path.is_absolute() && journal_path.is_dir());
    let driver = Driver::new(&journal_path, binding.target.clone());
    let decision = ApplyDecision { binding: binding.clone(), approved: intent.clone(), affirmative: true };
    let candidate = VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.approved_prepared_release.clone(), verified: true };
    let previous = VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.previous_verified_identity.clone(), verified: true };
    let backup = BackupCapability {
        binding: binding.clone(),
        previous: intent.inputs.previous_verified_identity.clone(),
        reference: intent.verified_backup.clone(),
        available: true,
        restore_verified: true,
    };
    assert_eq!(driver.apply(decision, candidate, previous, backup, &mut fixture), Outcome::RolledBack);
    assert_eq!(fixture.calls, ["apply", "candidate health", "restore", "previous health"]);
    assert_eq!(driver.observe(), Ok(journal::Status::Terminal { binding, intent, outcome: journal::Terminal::VerifiedRollback }));
    fixture.finish().unwrap();
}

fn observe_interruption() {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    struct NoEffects;
    impl Effects for NoEffects {
        type Error = io::Error;
        fn apply(&mut self, _: &Binding, _: &Intent) -> io::Result<()> {
            panic!("interrupted operation was replayed")
        }
        fn new_health(&mut self, _: &Binding, _: &Intent, _: Instant) -> io::Result<bool> {
            panic!("unexpected health check")
        }
        fn rollback(&mut self, _: &Binding, _: &Intent) -> io::Result<()> {
            panic!("unexpected rollback")
        }
        fn previous_health(&mut self, _: &Binding, _: &Intent, _: Instant) -> io::Result<bool> {
            panic!("unexpected health check")
        }
    }
    let directory = PathBuf::from(std::env::var_os("LINCHPIN_REHEARSAL_JOURNAL_DIR").expect("persistent journal directory required"));
    assert!(directory.is_absolute());
    let archive = PathBuf::from(std::env::var_os("LINCHPIN_REHEARSAL_ARCHIVE").expect("retained archive required"));
    assert!(archive.is_absolute() && std::fs::metadata(&archive).unwrap().len() <= 17 * 1024 * 1024);
    let mut digest = String::new();
    for byte in Sha256::digest(std::fs::read(archive).unwrap()) {
        write!(&mut digest, "{byte:02x}").unwrap();
    }
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(directory.join("cutover-journal.json")).unwrap()).unwrap();
    assert_eq!(record["binding"]["target"], "synthetic-service-state");
    assert_eq!(record["binding"]["generation"], 1);
    assert_eq!(record["candidate"], "synthetic-candidate");
    assert_eq!(record["previous"], "synthetic-previous");
    assert_eq!(record["backup"], digest);
    assert_eq!(record.get("outcome"), Some(&serde_json::Value::Null));
    let binding = Binding { target: "synthetic-service-state".into(), generation: 1 };
    let intent = Intent {
        inputs: Inputs { approved_prepared_release: "synthetic-candidate".into(), previous_verified_identity: "synthetic-previous".into() },
        verified_backup: digest,
    };
    let driver = Driver::new(directory, binding.target.clone());
    assert_eq!(driver.observe(), Ok(journal::Status::Interrupted));
    let decision = ApplyDecision { binding: binding.clone(), approved: intent.clone(), affirmative: true };
    let candidate = VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.approved_prepared_release.clone(), verified: true };
    let previous = VerifiedIdentity { binding: binding.clone(), reference: intent.inputs.previous_verified_identity.clone(), verified: true };
    let backup = BackupCapability {
        binding,
        previous: intent.inputs.previous_verified_identity,
        reference: intent.verified_backup,
        available: true,
        restore_verified: true,
    };
    assert_eq!(driver.apply(decision, candidate, previous, backup, &mut NoEffects), Outcome::JournalError(journal::Error::Busy));
}
