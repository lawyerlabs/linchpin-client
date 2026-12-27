//! Compare WSLC image inspection fields with exact registry manifest bytes.
//! Fetching, authentication, pulling and starting containers are separate steps.

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::PullError;
#[cfg(feature = "windows-pilot")]
use crate::release::IMAGE_ROLES;
use crate::release::IMAGE_ROLES_V4;

const MAX_MANIFEST: usize = 1024 * 1024;
const MAX_INSPECTION: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u8,
    media_type: Option<String>,
    config: Descriptor,
    layers: Vec<Descriptor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    digest: String,
    media_type: String,
    size: u64,
}

#[derive(Deserialize)]
struct Inspection {
    #[serde(rename = "RepoDigests")]
    repo_digests: Vec<String>,
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Os")]
    os: String,
    #[serde(rename = "Architecture")]
    architecture: String,
    #[cfg(windows)]
    #[serde(rename = "RootFS")]
    root_fs: Option<InspectedRootFs>,
}

#[cfg(windows)]
#[derive(Deserialize)]
struct InspectedRootFs {
    #[serde(rename = "Layers")]
    layers: Vec<String>,
}

fn digest(bytes: &[u8]) -> String {
    let bytes = Sha256::digest(bytes);
    let encoded: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256:{encoded}")
}

fn valid_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|value| value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
}

/// Partial inspection evidence. This cannot authorize an image pull or start:
/// WSLC's local manifest-to-layer binding is not established by image inspect.
pub struct InspectionEvidence {
    _private: (),
}

/// Compare registry manifest bytes with WSLC's reported configuration and repository.
/// The caller must supply the reference from authenticated, verified release metadata.
pub fn inspect_evidence(reference: &str, manifest: &[u8], inspection: &[u8]) -> Result<InspectionEvidence, PullError> {
    let manifest = pinned_manifest(reference, manifest)?;
    match_inspection(reference, &manifest, inspection)?;
    Ok(InspectionEvidence { _private: () })
}

fn pinned_manifest(reference: &str, manifest: &[u8]) -> Result<Manifest, PullError> {
    let (repository, expected_digest) = reference.split_once('@').ok_or(PullError)?;
    let known_repository = IMAGE_ROLES_V4.iter().any(|role| repository == format!("ghcr.io/lawyerlabs/linchpin/{role}"));
    #[cfg(feature = "windows-pilot")]
    let known_repository = known_repository || IMAGE_ROLES.iter().any(|role| repository == format!("ghcr.io/lawyerlabs/linchpin-pilot/{role}"));
    if !known_repository || manifest.len() > MAX_MANIFEST || digest(manifest) != expected_digest {
        return Err(PullError);
    }
    let manifest: Manifest = serde_json::from_slice(manifest).map_err(|_| PullError)?;
    if manifest.schema_version != 2
        || manifest.media_type.as_deref().is_some_and(|media| {
            !matches!(media, "application/vnd.oci.image.manifest.v1+json" | "application/vnd.docker.distribution.manifest.v2+json")
        })
        || !matches!(
            manifest.config.media_type.as_str(),
            "application/vnd.oci.image.config.v1+json" | "application/vnd.docker.container.image.v1+json"
        )
        || manifest.config.size == 0
        || !valid_digest(&manifest.config.digest)
        || manifest.layers.iter().any(|layer| {
            layer.size == 0
                || !valid_digest(&layer.digest)
                || !matches!(
                    layer.media_type.as_str(),
                    "application/vnd.oci.image.layer.v1.tar"
                        | "application/vnd.oci.image.layer.v1.tar+gzip"
                        | "application/vnd.oci.image.layer.v1.tar+zstd"
                        | "application/vnd.docker.image.rootfs.diff.tar.gzip"
                )
        })
    {
        return Err(PullError);
    }
    Ok(manifest)
}

fn match_inspection(reference: &str, manifest: &Manifest, inspection: &[u8]) -> Result<Inspection, PullError> {
    if inspection.len() > MAX_INSPECTION {
        return Err(PullError);
    }
    let records: Vec<Inspection> = serde_json::from_slice(inspection).map_err(|_| PullError)?;
    let [record]: [Inspection; 1] = records.try_into().map_err(|_| PullError)?;
    if record.id != manifest.config.digest
        || !record.repo_digests.iter().any(|actual| actual == reference)
        || record.os != "linux"
        || record.architecture != "amd64"
    {
        return Err(PullError);
    }
    Ok(record)
}

/// Local image IDs checked against a signed release and the manifest-bound config.
#[cfg(windows)]
pub struct PreparedImages {
    ids: std::collections::BTreeMap<String, String>,
}

#[cfg(windows)]
impl PreparedImages {
    pub fn image_id(&self, role: &str) -> Option<&str> {
        self.ids.get(role).map(String::as_str)
    }
}

#[cfg(windows)]
fn read_metadata(path: &std::path::Path) -> Result<Vec<u8>, PullError> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|_| PullError)?;
    if !file.metadata().map_err(|_| PullError)?.is_file() {
        return Err(PullError);
    }
    let mut bytes = Vec::new();
    file.take(MAX_MANIFEST as u64 + 1).read_to_end(&mut bytes).map_err(|_| PullError)?;
    if bytes.len() > MAX_MANIFEST {
        return Err(PullError);
    }
    Ok(bytes)
}

/// Read and validate each companion `manifest.json`/`config.json` pair for a release.
#[cfg(windows)]
fn companion_images<'a>(
    release: &'a crate::release::VerifiedRelease,
    directory: &std::path::Path,
) -> Result<Vec<(&'a crate::release::Image, Manifest, ImageConfig)>, PullError> {
    let mut images = Vec::new();
    for image in &release.manifest().images {
        let manifest_bytes = read_metadata(&directory.join(format!("{}.manifest.json", image.role)))?;
        let manifest = pinned_manifest(&image.reference, &manifest_bytes)?;
        let config_bytes = read_metadata(&directory.join(format!("{}.config.json", image.role)))?;
        let config = pinned_config(&manifest, &config_bytes)?;
        images.push((image, manifest, config));
    }
    Ok(images)
}

/// Verify a release's companion image metadata without pulling or starting anything.
#[cfg(windows)]
pub fn validate_companion_metadata(release: &crate::release::VerifiedRelease, directory: &std::path::Path) -> Result<(), PullError> {
    companion_images(release, directory).map(|_| ())
}

/// Pull the signed release and compare each local image with its supplied
/// registry manifest and config. WSLC reports the layer IDs in this check.
#[cfg(windows)]
pub fn prepare_release(
    release: &crate::release::VerifiedRelease,
    metadata_directory: &std::path::Path,
    mut inspected: impl FnMut(&str),
) -> Result<PreparedImages, PullError> {
    use std::{io::Read, path::Path, process::Stdio};

    if !release.is_published() || !release.windows_can_start() {
        return Err(PullError);
    }
    let folder = winsafe::SHGetKnownFolderPath(&winsafe::co::KNOWNFOLDERID::ProgramFiles, winsafe::co::KF::DEFAULT, None).map_err(|_| PullError)?;
    let executable = Path::new(&folder).join("WSL").join("wslc.exe");
    if !executable.is_absolute() {
        return Err(PullError);
    }
    let images = companion_images(release, metadata_directory)?;
    let mut ids = std::collections::BTreeMap::new();
    for (image, manifest, config) in images {
        run_wslc(&executable, &["pull", &image.reference], Stdio::null(), None, 300)?;
        let output = tempfile::tempfile().map_err(|_| PullError)?;
        let stdout = output.try_clone().map_err(|_| PullError)?;
        run_wslc(&executable, &["image", "inspect", &image.reference], stdout.into(), Some(&output), 30)?;
        use std::io::{Seek, SeekFrom};
        let mut output = output;
        output.seek(SeekFrom::Start(0)).map_err(|_| PullError)?;
        let mut bytes = Vec::new();
        output.take(MAX_INSPECTION as u64 + 1).read_to_end(&mut bytes).map_err(|_| PullError)?;
        let record = match_inspection(&image.reference, &manifest, &bytes)?;
        if record.root_fs.as_ref().map(|root| root.layers.as_slice()) != Some(config.rootfs.diff_ids.as_slice()) {
            return Err(PullError);
        }
        ids.insert(image.role.clone(), record.id);
        inspected(&image.role);
    }
    Ok(PreparedImages { ids })
}

#[cfg(windows)]
#[derive(Deserialize)]
struct ImageConfig {
    os: String,
    architecture: String,
    rootfs: ConfigRootFs,
}

#[cfg(windows)]
#[derive(Deserialize)]
struct ConfigRootFs {
    #[serde(rename = "type")]
    kind: String,
    diff_ids: Vec<String>,
}

#[cfg(windows)]
fn pinned_config(manifest: &Manifest, bytes: &[u8]) -> Result<ImageConfig, PullError> {
    if manifest.config.size != bytes.len() as u64 || manifest.config.digest != digest(bytes) {
        return Err(PullError);
    }
    let config: ImageConfig = serde_json::from_slice(bytes).map_err(|_| PullError)?;
    if config.os != "linux"
        || config.architecture != "amd64"
        || config.rootfs.kind != "layers"
        || config.rootfs.diff_ids.len() != manifest.layers.len()
        || !config.rootfs.diff_ids.iter().all(|id| valid_digest(id))
    {
        return Err(PullError);
    }
    Ok(config)
}

#[cfg(windows)]
pub(super) fn run_wslc(
    executable: &std::path::Path,
    args: &[&str],
    stdout: std::process::Stdio,
    capture: Option<&std::fs::File>,
    timeout_seconds: u64,
) -> Result<(), PullError> {
    run_wslc_inner(executable, args, stdout, capture, timeout_seconds, None)
}

#[cfg(windows)]
pub(super) fn run_wslc_stdin(executable: &std::path::Path, args: &[&str], input: &[u8], timeout_seconds: u64) -> Result<(), PullError> {
    run_wslc_inner(executable, args, std::process::Stdio::null(), None, timeout_seconds, Some(input))
}

#[cfg(any(windows, test))]
fn run_wslc_inner(
    executable: &std::path::Path,
    args: &[&str],
    stdout: std::process::Stdio,
    capture: Option<&std::fs::File>,
    timeout_seconds: u64,
    input: Option<&[u8]>,
) -> Result<(), PullError> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    let mut command = Command::new(executable);
    command.args(args);
    // The child must not inherit the firm-owner mail secret (SMTP password).
    command.env_remove(super::mail_init::OWNER_MAIL_ENV);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(stdout)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| PullError)?;
    let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
    std::thread::scope(|scope| {
        let writer = match (input, child.stdin.take()) {
            (Some(input), Some(mut stdin)) => Some(scope.spawn(move || stdin.write_all(input))),
            (None, None) => None,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(PullError);
            }
        };
        let result = loop {
            let oversized = capture.is_some_and(|file| file.metadata().map_or(true, |meta| meta.len() > MAX_INSPECTION as u64));
            match child.try_wait() {
                Ok(Some(status)) if status.success() && !oversized => break Ok(()),
                Ok(Some(_)) => break Err(PullError),
                Ok(None) if !oversized && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(PullError);
                }
            }
        };
        if writer.is_some_and(|writer| !matches!(writer.join(), Ok(Ok(())))) {
            return Err(PullError);
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (String, Vec<u8>, Vec<u8>) {
        let image = format!("sha256:{}", "b".repeat(64));
        let manifest = json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": { "digest": image, "mediaType": "application/vnd.oci.image.config.v1+json", "size": 123 },
            "layers": []
        })
        .to_string()
        .into_bytes();
        let reference = format!("ghcr.io/lawyerlabs/linchpin/auth@{}", digest(&manifest));
        let inspection = json!([{ "RepoDigests": [reference], "Id": image, "Os": "linux", "Architecture": "amd64" }]).to_string().into_bytes();
        (reference, manifest, inspection)
    }

    #[test]
    fn rejects_changed_manifest_and_mismatching_inspection_fields() {
        let (reference, manifest, inspection) = fixture();
        assert!(inspect_evidence(&reference, &manifest, &inspection).is_ok());
        let mut altered_manifest = manifest.clone();
        altered_manifest.push(b' ');
        assert!(inspect_evidence(&reference, &altered_manifest, &inspection).is_err());
        let mut bad: serde_json::Value = serde_json::from_slice(&inspection).unwrap();
        bad[0]["Id"] = json!(format!("sha256:{}", "c".repeat(64)));
        assert!(inspect_evidence(&reference, &manifest, &serde_json::to_vec(&bad).unwrap()).is_err());
        bad[0]["Id"] = serde_json::from_slice::<serde_json::Value>(&inspection).unwrap()[0]["Id"].clone();
        bad[0]["Architecture"] = json!("arm64");
        assert!(inspect_evidence(&reference, &manifest, &serde_json::to_vec(&bad).unwrap()).is_err());
    }

    #[test]
    fn rejects_incomplete_manifest_even_when_its_digest_matches() {
        let (_, manifest, inspection) = fixture();
        let original: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        for change in ["missing_layers", "bad_layer", "missing_config_size"] {
            let mut value = original.clone();
            match change {
                "missing_layers" => {
                    value.as_object_mut().unwrap().remove("layers");
                }
                "bad_layer" => {
                    value["layers"] = json!([{ "digest": "sha256:bad", "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "size": 10 }])
                }
                _ => {
                    value["config"].as_object_mut().unwrap().remove("size");
                }
            }
            let bytes = serde_json::to_vec(&value).unwrap();
            let reference = format!("ghcr.io/lawyerlabs/linchpin/auth@{}", digest(&bytes));
            let mut record: serde_json::Value = serde_json::from_slice(&inspection).unwrap();
            record[0]["RepoDigests"] = json!([reference]);
            assert!(inspect_evidence(&reference, &bytes, &serde_json::to_vec(&record).unwrap()).is_err());
        }
    }

    #[test]
    fn accepts_oci_manifest_without_optional_media_type() {
        let (_, manifest, inspection) = fixture();
        let mut value: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        value.as_object_mut().unwrap().remove("mediaType");
        let bytes = serde_json::to_vec(&value).unwrap();
        let reference = format!("ghcr.io/lawyerlabs/linchpin/auth@{}", digest(&bytes));
        let mut record: serde_json::Value = serde_json::from_slice(&inspection).unwrap();
        record[0]["RepoDigests"] = json!([reference]);
        assert!(inspect_evidence(&reference, &bytes, &serde_json::to_vec(&record).unwrap()).is_ok());
    }

    #[cfg(all(unix, not(windows)))]
    #[test]
    fn blocked_stdin_write_is_stopped_by_the_child_deadline() {
        let input = vec![b'x'; 16 * 1024 * 1024];
        let result = run_wslc_inner(std::path::Path::new("/bin/sleep"), &["30"], std::process::Stdio::null(), None, 1, Some(&input));
        assert!(result.is_err());
    }
}
