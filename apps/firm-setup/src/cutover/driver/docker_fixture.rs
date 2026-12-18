//! Test-only, opt-in local fixture primitives; not a backup or release adapter.
//! The caller must trust the local fixture image, Docker CLI, and daemon. An
//! unconfirmed create can leave an unidentifiable daemon-side container;
//! report uncertainty rather than attempting an unsafe cleanup by name.

use super::{Binding, Effects, Intent};
use crate::prepare::{PullError, docker::command};
use serde_json::Value;
use std::{
    process::Command,
    time::{Duration, Instant},
};

const LABEL: &str = "org.linchpin.cutover-fixture";
const LABEL_VALUE: &str = "revision-1";
const ENTRYPOINT: &str = "/cutover-http-fixture";
const IDENTITY: &[u8] = b"cutover-http-fixture revision 1\n";
const COMMAND_BUDGET: Duration = Duration::from_secs(15);

pub(super) trait Runner {
    fn run(&mut self, args: &[&str], deadline: Instant) -> Result<Vec<u8>, PullError>;
}

pub(super) struct Docker;
impl Runner for Docker {
    fn run(&mut self, args: &[&str], deadline: Instant) -> Result<Vec<u8>, PullError> {
        let timeout = deadline.checked_duration_since(Instant::now()).ok_or(PullError)?;
        let mut cmd = Command::new("docker");
        cmd.args(args);
        command::capture(cmd, timeout)
    }
}

fn digest(id: &str) -> bool {
    id.len() == 71 && id.starts_with("sha256:") && id[7..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn container_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy)]
pub(super) enum Candidate {
    Healthy,
    Unhealthy,
}
impl Candidate {
    fn mode(self) -> &'static str {
        match self {
            Self::Healthy => "serve-healthy",
            Self::Unhealthy => "serve-unhealthy",
        }
    }
}

pub(super) struct Fixture<R> {
    runner: R,
    image: String,
    candidate_mode: Candidate,
    previous: Option<String>,
    candidate: Option<String>,
    uncertain_create: bool,
}
impl<R: Runner> Fixture<R> {
    // The caller provides the full locally built image ID after an explicit opt-in.
    // Construction validates only; it does not contact Docker or existing stacks.
    pub(super) fn new(runner: R, image: String, candidate_mode: Candidate) -> Result<Self, PullError> {
        if !digest(&image) {
            return Err(PullError);
        }
        Ok(Self { runner, image, candidate_mode, previous: None, candidate: None, uncertain_create: false })
    }
    fn run(&mut self, args: &[&str]) -> Result<Vec<u8>, PullError> {
        self.runner.run(args, Instant::now() + COMMAND_BUDGET)
    }
    fn image_check(&mut self) -> Result<(), PullError> {
        let image = self.image.clone();
        let value: Value = serde_json::from_slice(&self.run(&["image", "inspect", "--format", "{{json .}}", &image])?).map_err(|_| PullError)?;
        if value["Id"] != image
            || value["Config"]["Labels"][LABEL] != LABEL_VALUE
            || value["Config"]["Entrypoint"] != serde_json::json!([ENTRYPOINT])
            || value["Config"]["User"] != "65532:65532"
            || !empty_or_null(&value["Config"]["Volumes"])
            || !empty_or_null(&value["Config"]["ExposedPorts"])
        {
            return Err(PullError);
        }
        Ok(())
    }
    pub(super) fn create(&mut self, candidate: bool) -> Result<(), PullError> {
        if self.uncertain_create || if candidate { self.candidate.is_some() } else { self.previous.is_some() } {
            return Err(PullError);
        }
        self.image_check()?;
        let image = self.image.clone();
        let mode = if candidate { self.candidate_mode.mode() } else { "serve-healthy" };
        // An unusable response might still follow a daemon-side create.
        // Do not clear this fence without an exact owned container ID.
        self.uncertain_create = true;
        let output = self.run(&[
            "create",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=64",
            "--entrypoint",
            ENTRYPOINT,
            &image,
            mode,
        ])?;
        let id = std::str::from_utf8(&output).map_err(|_| PullError)?.trim_end_matches('\n');
        if !container_id(id) {
            return Err(PullError);
        }
        let id = id.to_owned();
        self.uncertain_create = false;
        if candidate {
            self.candidate = Some(id.clone());
        } else {
            self.previous = Some(id.clone());
        }
        let value: Value = serde_json::from_slice(&self.run(&["inspect", "--format", "{{json .}}", &id])?).map_err(|_| PullError)?;
        let host = &value["HostConfig"];
        if value["Id"] != id
            || value["Image"] != image
            || value["Config"]["Entrypoint"] != serde_json::json!([ENTRYPOINT])
            || value["Config"]["Cmd"] != serde_json::json!([mode])
            || value["Config"]["User"] != "65532:65532"
            || host["NetworkMode"] != "none"
            || host["Privileged"] != false
            || host["ReadonlyRootfs"] != true
            || host["CapDrop"] != serde_json::json!(["ALL"])
            || !(host["SecurityOpt"] == serde_json::json!(["no-new-privileges"])
                || host["SecurityOpt"] == serde_json::json!(["no-new-privileges:true"]))
            || host["PidsLimit"] != 64
            || !empty_or_null(&host["CapAdd"])
            || !empty_or_null(&host["Devices"])
            || host["PublishAllPorts"] != false
            || !empty_or_null(&host["PortBindings"])
            || !empty_or_null(&host["Binds"])
            || !empty_or_null(&value["Mounts"])
            || value["State"]["Running"] != false
        {
            return Err(PullError);
        }
        self.run(&["start", &id])?;
        if self.run(&["exec", &id, ENTRYPOINT, "identity"])? != IDENTITY {
            return Err(PullError);
        }
        Ok(())
    }
    pub(super) fn health(&mut self, candidate: bool, deadline: Instant) -> Result<bool, PullError> {
        let id = if candidate { &self.candidate } else { &self.previous }.clone().ok_or(PullError)?;
        for mode in ["identity", "probe-live"] {
            let output = self.runner.run(&["exec", &id, ENTRYPOINT, mode], deadline)?;
            if mode == "identity" && output != IDENTITY {
                return Err(PullError);
            }
        }
        match self.runner.run(&["exec", &id, ENTRYPOINT, "readiness-status"], deadline)?.as_slice() {
            b"ready\n" => Ok(true),
            b"not-ready\n" => Ok(false),
            _ => Err(PullError),
        }
    }
    // Explicit cleanup reports errors and unconfirmed create; it only names owned IDs.
    pub(super) fn cleanup(&mut self) -> Result<(), PullError> {
        let mut ok = !self.uncertain_create;
        if !ok {
            eprintln!("synthetic fixture create outcome uncertain; confirm daemon state before retrying");
        }
        for candidate in [true, false] {
            let id = if candidate { &self.candidate } else { &self.previous }.clone();
            if let Some(id) = id {
                if self.run(&["rm", "--force", "--volumes", &id]).is_ok() {
                    if candidate {
                        self.candidate = None;
                    } else {
                        self.previous = None;
                    }
                } else {
                    ok = false;
                }
            }
        }
        if ok { Ok(()) } else { Err(PullError) }
    }
}
fn empty_or_null(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty) || value.as_object().is_some_and(serde_json::Map::is_empty)
}

// Bind these effects to fixture-only identities; backup evidence is deliberately
// not produced here and must come from a separate independently verified lane.
impl<R: Runner> Effects for Fixture<R> {
    type Error = PullError;
    fn apply(&mut self, _: &Binding, intent: &Intent) -> Result<(), PullError> {
        if intent.inputs.approved_prepared_release != "fixture-candidate"
            || intent.inputs.previous_verified_identity != "fixture-previous"
            || self.uncertain_create
            || self.candidate.is_some()
        {
            return Err(PullError);
        }
        let previous = self.previous.clone().ok_or(PullError)?;
        self.run(&["stop", "--time", "3", &previous])?;
        self.create(true)
    }
    fn new_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, PullError> {
        self.health(true, deadline)
    }
    fn rollback(&mut self, _: &Binding, _: &Intent) -> Result<(), PullError> {
        if self.uncertain_create {
            return Err(PullError);
        }
        if let Some(id) = self.candidate.clone() {
            self.run(&["rm", "--force", "--volumes", &id])?;
            self.candidate = None;
        }
        let previous = self.previous.clone().ok_or(PullError)?;
        self.run(&["start", &previous])?;
        Ok(())
    }
    fn previous_health(&mut self, _: &Binding, _: &Intent, deadline: Instant) -> Result<bool, PullError> {
        self.health(false, deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    #[derive(Default)]
    struct Script {
        calls: Vec<Vec<String>>,
        outputs: VecDeque<Result<Vec<u8>, PullError>>,
    }
    impl Runner for Script {
        fn run(&mut self, args: &[&str], deadline: Instant) -> Result<Vec<u8>, PullError> {
            assert!(deadline > Instant::now());
            self.calls.push(args.iter().map(|s| (*s).to_owned()).collect());
            self.outputs.pop_front().unwrap()
        }
    }
    fn image() -> String {
        format!("sha256:{}", "a".repeat(64))
    }
    fn id() -> String {
        "b".repeat(64)
    }
    fn bytes(value: Value) -> Result<Vec<u8>, PullError> {
        Ok(serde_json::to_vec(&value).unwrap())
    }
    fn script(inspect_network: &str) -> Script {
        let image = image();
        let id = id();
        let mut outputs = VecDeque::new();
        outputs
            .push_back(bytes(serde_json::json!({"Id":image,"Config":{"Labels":{LABEL:LABEL_VALUE},"Entrypoint":[ENTRYPOINT],"User":"65532:65532"}})));
        outputs.push_back(Ok(format!("{id}\n").into_bytes()));
        outputs.push_back(bytes(serde_json::json!({"Id":id,"Image":image,"Config":{"Entrypoint":[ENTRYPOINT],"Cmd":["serve-healthy"],"User":"65532:65532"},"HostConfig":{"NetworkMode":inspect_network,"Privileged":false,"ReadonlyRootfs":true,"CapDrop":["ALL"],"SecurityOpt":["no-new-privileges"],"PidsLimit":64,"PublishAllPorts":false,"PortBindings":null,"Binds":null},"Mounts":[],"State":{"Running":false}})));
        Script { calls: vec![], outputs }
    }
    // Requires both explicit opt-in and the full trusted, locally built image ID.
    // The label must be applied at local build time; it is not a trust signature.
    #[test]
    fn opt_in_local_docker_fixture() {
        if std::env::var("LINCHPIN_CUTOVER_DOCKER_OPT_IN").as_deref() != Ok("yes") {
            return;
        }
        let image = std::env::var("LINCHPIN_CUTOVER_FIXTURE_IMAGE_ID").expect("supply the trusted full local image ID");
        let mut f = Fixture::new(Docker, image, Candidate::Unhealthy).expect("invalid image ID");
        let result = (|| {
            let binding = Binding { target: "fixture".into(), generation: 1 };
            let intent = Intent {
                inputs: crate::cutover::Inputs {
                    approved_prepared_release: "fixture-candidate".into(),
                    previous_verified_identity: "fixture-previous".into(),
                },
                // Adapter smoke only: no driver or backup assertion here.
                verified_backup: String::new(),
            };
            f.create(false)?;
            if !f.health(false, Instant::now() + Duration::from_secs(10))? {
                return Err(PullError);
            }
            f.apply(&binding, &intent)?;
            if f.health(true, Instant::now() + Duration::from_secs(10))? {
                return Err(PullError);
            }
            f.rollback(&binding, &intent)?;
            if !f.health(false, Instant::now() + Duration::from_secs(10))? {
                return Err(PullError);
            }
            Ok::<(), PullError>(())
        })();
        let cleaned = f.cleanup();
        assert!(result.is_ok(), "fixture rehearsal failed");
        assert!(cleaned.is_ok(), "fixture cleanup failed");
    }
    #[test]
    fn rejects_bad_ids_without_contacting_docker() {
        assert!(Fixture::new(Script::default(), "ubuntu:latest".into(), Candidate::Healthy).is_err());
        let f = Fixture::new(Script::default(), image(), Candidate::Unhealthy).unwrap();
        assert!(f.runner.calls.is_empty());
    }
    #[test]
    fn rejects_isolation_mismatch_before_start_and_removes_only_owned_id() {
        let mut f = Fixture::new(script("host"), image(), Candidate::Healthy).unwrap();
        assert!(f.create(false).is_err());
        f.runner.outputs.push_back(Ok(vec![]));
        assert!(f.cleanup().is_ok());
        assert_eq!(f.runner.calls.last().unwrap(), &["rm", "--force", "--volumes", &id()]);
        assert!(!f.runner.calls.iter().any(|c| c[0] == "start"));
    }
    #[test]
    fn infrastructure_failure_is_not_a_negative_readiness_report() {
        for (reply, expected) in [(Ok(b"not-ready\n".to_vec()), Ok(false)), (Err(PullError), Err(PullError)), (Ok(vec![]), Err(PullError))] {
            let mut s = Script::default();
            s.outputs.extend([Ok(IDENTITY.to_vec()), Ok(vec![]), reply]);
            let mut f = Fixture::new(s, image(), Candidate::Unhealthy).unwrap();
            f.candidate = Some(id());
            assert_eq!(f.health(true, Instant::now() + Duration::from_secs(2)), expected);
        }
    }
    #[test]
    fn uncertain_create_refuses_further_starts_and_cleanup_by_guess() {
        for reply in [Ok(b"truncated-id\n".to_vec()), Err(PullError)] {
            let mut s = script("none");
            s.outputs[1] = reply;
            let mut f = Fixture::new(s, image(), Candidate::Healthy).unwrap();
            assert!(f.create(false).is_err());
            assert!(f.create(false).is_err());
            assert!(f.cleanup().is_err());
            assert_eq!(f.runner.calls.len(), 2);
        }
    }
    #[test]
    fn image_declared_volume_is_rejected_before_create() {
        let mut s = script("none");
        let mut image: Value = serde_json::from_slice(s.outputs[0].as_ref().unwrap()).unwrap();
        image["Config"]["Volumes"] = serde_json::json!({"/data": {}});
        s.outputs[0] = bytes(image);
        let mut f = Fixture::new(s, self::image(), Candidate::Healthy).unwrap();
        assert!(f.create(false).is_err());
        assert_eq!(f.runner.calls.len(), 1);
    }
    #[test]
    fn verifies_identity_and_both_probes_with_one_deadline() {
        let mut s = script("none");
        s.outputs.extend([Ok(vec![]), Ok(IDENTITY.to_vec()), Ok(IDENTITY.to_vec()), Ok(vec![]), Ok(b"ready\n".to_vec())]);
        let mut f = Fixture::new(s, image(), Candidate::Healthy).unwrap();
        f.create(false).unwrap();
        assert!(f.health(false, Instant::now() + Duration::from_secs(2)).unwrap());
        let modes: Vec<_> = f.runner.calls.iter().filter(|c| c[0] == "exec").map(|c| c[3].as_str()).collect();
        assert_eq!(modes, ["identity", "identity", "probe-live", "readiness-status"]);
    }
}
