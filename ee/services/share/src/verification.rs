//! Fixed synthetic sender and recipient journey, owned and run entirely by Share.

use crate::ApiError;
use crate::store::{Gated, Store};
use linchpin_share_workflow::manifest::MAX_TOTAL;
use linchpin_share_workflow::wire::ErrorCode;
use linchpin_share_workflow::workflow::{Options, SourceFile, UploadPlan, Workflow};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::time::Instant;
use zeroize::Zeroizing;

const CONTENT: &[u8] = b"Linchpin Share verification.\n";

/// Identifies the running server executable and the exact viewer bytes loaded at startup.
#[derive(Clone)]
pub struct Context {
    pub(crate) origin: String,
    pub(crate) bundle_id: String,
}

impl Context {
    pub fn for_running(origin: &str, viewer: &crate::viewer::ViewerFiles) -> Result<Self, std::io::Error> {
        use std::io::Read;
        if origin.len() > 1024 || crate::config::check_public_url(origin).is_err() || linchpin_share_client::ServerUrl::parse(origin).is_err() {
            return Err(std::io::Error::other("invalid recipient origin"));
        }
        #[cfg(target_os = "linux")]
        let mut executable = std::fs::File::open("/proc/self/exe")?;
        #[cfg(not(target_os = "linux"))]
        let mut executable = std::fs::File::open(std::env::current_exe()?)?;
        let before = executable.metadata()?;
        let mut hash = Sha256::new();
        hash.update(b"linchpin-share-bundle-v1\0");
        hash.update(before.len().to_be_bytes());
        let mut buffer = [0u8; 8192];
        let mut total = 0u64;
        loop {
            let count = executable.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total = total.saturating_add(count as u64);
            hash.update(&buffer[..count]);
        }
        let after = executable.metadata()?;
        if total != before.len() || before.len() != after.len() || before.modified()? != after.modified()? {
            return Err(std::io::Error::other("running bundle changed while being identified"));
        }
        hash.update((viewer.js.len() as u64).to_be_bytes());
        hash.update(&viewer.js);
        hash.update((viewer.wasm.len() as u64).to_be_bytes());
        hash.update(&viewer.wasm);
        let bundle_id = format!("sha256:{}", hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        Ok(Self { origin: origin.trim_end_matches('/').to_owned(), bundle_id })
    }
}

pub(crate) enum Outcome {
    NotStarted(Gated),
    Finished { received: bool, cleanup_complete: bool },
}

fn unavailable() -> ApiError {
    ApiError(ErrorCode::ServiceUnavailable)
}

/// Caller has already checked admission and effect. No caller-supplied content or key enters here.
pub(crate) fn run(store: &Store, origin: &str, sent: Instant) -> Outcome {
    let prepared = || -> Result<Workflow, ApiError> {
        let mut workflow = Workflow::new();
        workflow.set_options(Options { expires_in_secs: 3600, ..Options::default() }).map_err(|_| unavailable())?;
        workflow
            .add_file(SourceFile { name: "verification.txt".into(), media_type: "text/plain".into(), bytes: CONTENT.to_vec() })
            .map_err(|_| unavailable())?;
        workflow.review(MAX_TOTAL).map_err(|_| unavailable())?;
        workflow.prepare_upload(&mut linchpin_share_workflow::os_random).map_err(|_| unavailable())?;
        Ok(workflow)
    };
    let workflow = match prepared() {
        Ok(workflow) => workflow,
        Err(error) => return Outcome::NotStarted(Gated::Failed(error)),
    };
    let linchpin_share_workflow::workflow::Stage::Uploading(plan) = workflow.stage() else {
        return Outcome::NotStarted(Gated::Failed(unavailable()));
    };
    let device = match store.begin_verification(sent, plan.id) {
        Ok(device) => device,
        Err(error) => return Outcome::NotStarted(error),
    };
    let received = upload_and_open(store, &device.token, plan, origin).is_ok();
    let cleanup_complete = store.finish_verification(device).is_ok();
    Outcome::Finished { received, cleanup_complete }
}

fn upload_and_open(store: &Store, token: &linchpin_share_workflow::wire::Token, plan: &UploadPlan, origin: &str) -> Result<(), ApiError> {
    store.create_share(token, &plan.create_request())?;
    for object in 0..plan.object_count() {
        let object = u32::try_from(object).map_err(|_| unavailable())?;
        for (part, bytes) in plan.parts(object as usize).enumerate() {
            let part = u32::try_from(part).map_err(|_| unavailable())?;
            let len = u64::try_from(bytes.len()).map_err(|_| unavailable())?;
            store.plan_part(token, &plan.id, object, part, Some(len))?;
            let temp = store.blobs()?.temp_path(&plan.id)?;
            let result = (|| -> Result<(), ApiError> {
                let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
                file.write_all(bytes)?;
                file.sync_all()?;
                drop(file);
                store.finish_part(token, &plan.id, object, part, len, &temp)
            })();
            let _ = std::fs::remove_file(&temp);
            result?;
        }
    }
    store.commit_verification_share(token, &plan.id, &plan.idempotency_key_text())?;
    let link = Zeroizing::new(plan.link(origin).format());
    let output = tempfile::tempdir()?;
    let opened = linchpin_share_client::share::open(&link, None, output.path()).map_err(|_| unavailable())?;
    let [file] = opened.files.as_slice() else { return Err(unavailable()) };
    if !opened.completed || std::fs::read(file)? != CONTENT {
        return Err(unavailable());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;

    #[test]
    fn bundle_observation_changes_with_the_loaded_viewer() -> std::io::Result<()> {
        let mut viewer = crate::viewer::ViewerFiles { js: Bytes::from_static(b"synthetic viewer"), wasm: Bytes::from_static(b"\0asm synthetic") };
        let first = Context::for_running("https://share.example.test", &viewer)?;
        viewer.js = Bytes::from_static(b"changed synthetic viewer");
        let second = Context::for_running("https://share.example.test", &viewer)?;
        assert_ne!(first.bundle_id, second.bundle_id);
        assert_eq!(first.origin, second.origin);
        assert!(Context::for_running("https://user@share.example.test", &viewer).is_err());
        Ok(())
    }
}
