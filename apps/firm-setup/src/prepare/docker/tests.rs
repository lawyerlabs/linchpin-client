use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Fake {
    responses: VecDeque<Result<Vec<u8>, PullError>>,
    calls: Vec<Vec<String>>,
}
impl Runner for Fake {
    fn run(&mut self, args: &[&str]) -> Result<Vec<u8>, PullError> {
        self.calls.push(args.iter().map(|s| (*s).to_owned()).collect());
        self.responses.pop_front().unwrap_or(Err(PullError))
    }
}
fn reference() -> String {
    format!("ghcr.io/lawyerlabs/linchpin/auth@sha256:{}", "a".repeat(64))
}
fn inspect(reference: &str, descriptor: &str, os: &str, arch: &str) -> Vec<u8> {
    serde_json::json!({"RepoDigests":[reference], "Id":descriptor, "Descriptor":{"digest":descriptor, "mediaType":"application/vnd.oci.image.manifest.v1+json"}, "Os":os, "Architecture":arch}).to_string().into_bytes()
}
fn engine(output: Vec<u8>) -> Engine<Fake> {
    Engine { runner: Fake { responses: [Ok(vec![]), Ok(output)].into(), ..Fake::default() } }
}
#[test]
fn accepts_only_independently_inspected_manifest_identity() {
    let reference = reference();
    let digest = reference.split_once('@').unwrap().1;
    let mut engine = engine(inspect(&reference, digest, "linux", "amd64"));
    assert_eq!(engine.pull(&reference), Ok(reference.clone()));
    assert_eq!(engine.runner.calls[0], ["image", "pull", "--quiet", "--platform", "linux/amd64", &reference]);
    assert_eq!(engine.runner.calls[1], ["image", "inspect", "--platform", "linux/amd64", "--format", "{{json .}}", &reference]);
}
#[test]
fn rejects_unproved_binding_or_platform() {
    let reference = reference();
    let digest = reference.split_once('@').unwrap().1;
    for output in [
        inspect(&reference, &format!("sha256:{}", "c".repeat(64)), "linux", "amd64"),
        inspect("other", digest, "linux", "amd64"),
        inspect(&reference, digest, "linux", "arm64"),
        String::from_utf8(inspect(&reference, digest, "linux", "amd64"))
            .unwrap()
            .replace("application/vnd.oci.image.manifest.v1+json", "application/vnd.oci.image.index.v1+json")
            .into_bytes(),
        {
            let mut data: serde_json::Value = serde_json::from_slice(&inspect(&reference, digest, "linux", "amd64")).unwrap();
            data["Id"] = serde_json::Value::String(format!("sha256:{}", "b".repeat(64)));
            serde_json::to_vec(&data).unwrap()
        },
        b"{}".to_vec(),
    ] {
        assert_eq!(engine(output).pull(&reference), Err(PullError));
    }
}
#[test]
fn pull_failure_never_inspects() {
    let mut engine = Engine { runner: Fake::default() };
    assert_eq!(engine.pull(&reference()), Err(PullError));
    assert_eq!(engine.runner.calls.len(), 1);
}
#[cfg(target_os = "linux")]
#[test]
fn local_command_capture_handles_inherited_pipe_timeout_overflow_and_failure() {
    use std::{process::Command, time::Duration};

    let shell = |script: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    };
    assert_eq!(command::capture(shell("printf ready"), Duration::from_secs(2)), Ok(b"ready".to_vec()));
    assert_eq!(command::capture(shell("sleep 1 &"), Duration::from_millis(100)), Err(PullError));
    assert_eq!(command::capture(shell("exec sleep 1"), Duration::from_millis(100)), Err(PullError));
    assert_eq!(command::capture(shell("head -c 1048577 /dev/zero"), Duration::from_secs(2)), Err(PullError));
    assert_eq!(command::capture(shell("printf incomplete; exit 1"), Duration::from_secs(2)), Err(PullError));
}

#[cfg(target_os = "linux")]
#[test]
fn a_fenced_command_ends_with_all_its_processes_or_reports_that_it_did_not() {
    use command::{Failed, capture_fenced};
    use std::{process::Command, time::Duration};

    let lock = tempfile::NamedTempFile::new().unwrap();
    let run = |script: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        capture_fenced(command, Duration::from_millis(200), lock.reopen().unwrap(), Duration::from_secs(1))
    };
    assert_eq!(run("printf ready"), Ok(b"ready".to_vec()));
    assert_eq!(run("sleep 5 & wait"), Err(Failed { ended: true }));
    assert_eq!(run("sleep 5 & exit 1"), Err(Failed { ended: true }));
    // This process leaves the group, so it cannot be killed with it.
    assert_eq!(run("setsid sleep 3 & wait"), Err(Failed { ended: false }));
}

#[test]
fn rejects_invalid_references_before_invoking_docker() {
    for reference in [
        "ghcr.io/elsewhere/auth:latest".to_owned(),
        format!("ghcr.io/lawyerlabs/linchpin/auth@sha256:{}", "A".repeat(64)),
        format!("ghcr.io/lawyerlabs/linchpin/other@sha256:{}", "a".repeat(64)),
    ] {
        let mut engine = engine(vec![]);
        assert_eq!(engine.pull(&reference), Err(PullError));
        assert!(engine.runner.calls.is_empty());
    }
}
