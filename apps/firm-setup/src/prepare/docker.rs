//! Linux Docker CLI adapter for `stack`. Only a directly pinned platform manifest
//! is accepted. The caller must trust the Docker CLI, daemon, configuration and
//! credential helpers. A failed pull can leave image cache changes.

use super::{ImageEngine, PullError};
use crate::release::{IMAGE_ROLES_V4, PULL_REPOSITORY};
use serde::Deserialize;
#[cfg(target_os = "linux")]
pub(crate) mod command;

trait Runner {
    fn run(&mut self, args: &[&str]) -> Result<Vec<u8>, PullError>;
}

struct DockerRunner;

/// Low-level Docker image-only adapter. It does not authenticate or confirm a
/// release, and is not a production entry point. Call only after an explicit
/// confirmation gates `prepare::operation::execute`; constructing it does
/// not invoke Docker.
pub struct DockerEngine {
    inner: Engine<DockerRunner>,
}

struct Engine<R> {
    runner: R,
}

impl DockerEngine {
    pub fn new() -> Self {
        Self { inner: Engine { runner: DockerRunner } }
    }
}

impl ImageEngine for DockerEngine {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        self.inner.pull(reference)
    }
}

impl Default for DockerEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Runner for DockerRunner {
    fn run(&mut self, args: &[&str]) -> Result<Vec<u8>, PullError> {
        #[cfg(target_os = "linux")]
        return command::docker(args);
        #[cfg(not(target_os = "linux"))]
        {
            let _ = args;
            Err(PullError)
        }
    }
}

#[derive(Deserialize)]
struct Inspection {
    #[serde(rename = "RepoDigests")]
    repo_digests: Vec<String>,
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Descriptor")]
    descriptor: Descriptor,
    #[serde(rename = "Os")]
    os: String,
    #[serde(rename = "Architecture")]
    architecture: String,
}
#[derive(Deserialize)]
struct Descriptor {
    digest: String,
    #[serde(rename = "mediaType")]
    media_type: String,
}

fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

impl<R: Runner> ImageEngine for Engine<R> {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        let (repository, digest) = reference.split_once('@').ok_or(PullError)?;
        if !valid_digest(digest) || !IMAGE_ROLES_V4.iter().any(|role| repository == format!("{PULL_REPOSITORY}{role}")) {
            return Err(PullError);
        }
        self.runner.run(&["image", "pull", "--quiet", "--platform", "linux/amd64", reference])?;
        let output = self.runner.run(&["image", "inspect", "--platform", "linux/amd64", "--format", "{{json .}}", reference])?;
        let inspection: Inspection = serde_json::from_slice(&output).map_err(|_| PullError)?;
        if !inspection.repo_digests.iter().any(|found| found == reference)
            || inspection.descriptor.digest != digest
            || !matches!(
                inspection.descriptor.media_type.as_str(),
                "application/vnd.oci.image.manifest.v1+json" | "application/vnd.docker.distribution.manifest.v2+json"
            )
            // Docker v29's containerd store reports the selected manifest in
            // both fields for platform-specific inspect. This is not a config ID.
            || inspection.id != digest
            || inspection.os != "linux"
            || inspection.architecture != "amd64"
        {
            return Err(PullError);
        }
        Ok(reference.to_owned())
    }
}

#[cfg(test)]
mod tests;
