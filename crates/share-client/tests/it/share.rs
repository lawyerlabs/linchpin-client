//! Upload and open against the real service (spec §8.2), including the hostile-name and
//! never-overwrite rules (spec §9.2). Synthetic data only.

use super::*;
use linchpin_share_client::share::open;
use linchpin_share_workflow::keys::Password;
use linchpin_share_workflow::manifest::MAX_TOTAL;
use linchpin_share_workflow::password;
use linchpin_share_workflow::wire::PART_BYTES;
use linchpin_share_workflow::workflow::{Options, SourceFile, Stage, Workflow};
use std::io::ErrorKind;

/// A deterministic counter: every byte filled is the next value, wrapping.
fn counter() -> impl FnMut(&mut [u8]) -> linchpin_share_workflow::Result<()> {
    let mut n = 0u8;
    move |buf: &mut [u8]| {
        for byte in buf.iter_mut() {
            *byte = n;
            n = n.wrapping_add(1);
        }
        Ok(())
    }
}

/// A sender enrolled with the service.
fn sender() -> (Server, Client) {
    let server = Server::start();
    let client = server.client("device.json");
    client.enrol(&server.url, &server.code(), "Test laptop").unwrap();
    (server, client)
}

/// A reviewed workflow with the note and the files, ready to upload.
fn reviewed(note: &str, files: &[(&str, &[u8])], password: Option<Password>) -> Workflow {
    let mut workflow = Workflow::new();
    workflow.set_note(note).unwrap();
    for (name, bytes) in files {
        workflow.add_file(SourceFile { name: (*name).into(), media_type: "application/octet-stream".into(), bytes: bytes.to_vec() }).unwrap();
    }
    workflow.set_options(Options { password, ..Options::default() }).unwrap();
    workflow.review(MAX_TOTAL).unwrap();
    workflow
}

fn is_empty(dir: &std::path::Path) -> bool {
    dir.read_dir().unwrap().next().is_none()
}

// Simulate a response lost after the server stored a part or committed the share.
// The retry must reuse the original envelope and finish with exactly one share.
#[test]
fn retry_recovers_stored_parts_and_a_lost_commit_response() {
    for committed in [false, true] {
        let (server, client) = sender();
        let mut workflow = reviewed("retry snapshot", &[("report.txt", b"reviewed bytes")], None);
        let plan = workflow.prepare_upload(&mut counter()).unwrap();
        let token = linchpin_share_workflow::wire::Token::parse(
            &CredentialFile::new(server.dir.path().join("device.json")).load().unwrap().unwrap().access_token,
        )
        .unwrap();
        server.store.create_share(&token, &plan.create_request()).unwrap();
        let objects = if committed { plan.object_count() } else { 1 };
        for object in 0..objects {
            for (part, bytes) in plan.parts(object).enumerate() {
                let folder = server.dir.path().join("blobs").join(plan.id.encode());
                std::fs::create_dir_all(&folder).unwrap();
                let temp = folder.join("upload.part");
                std::fs::write(&temp, bytes).unwrap();
                server.store.finish_part(&token, &plan.id, object as u32, part as u32, bytes.len() as u64, &temp).unwrap();
            }
        }
        let original_id = plan.id.encode();
        if committed {
            server.store.commit_share(&token, &plan.id, &plan.idempotency_key_text()).unwrap();
            assert_eq!(server.store.plan_usage().unwrap().used, 1, "the lost commit was counted once");
        }
        workflow.failed().unwrap();
        let shared = client.upload(&mut workflow, &mut counter()).unwrap();
        assert_eq!(shared.share_id, original_id, "retry must preserve the original share");
        assert_eq!(client.list().unwrap().shares.len(), 1, "retry must not duplicate it");
        assert_eq!(server.store.plan_usage().unwrap().used, 1, "retry must not consume a second allowance");
        let out = tempfile::tempdir().unwrap();
        let opened = open(shared.link(), None, out.path()).unwrap();
        assert_eq!(std::fs::read(&opened.files[0]).unwrap(), b"reviewed bytes");
    }
}

#[test]
fn the_unfinished_upload_limits_read_as_rate_limited_on_create_and_on_a_part() {
    for limits in [Limits { max_uncommitted_shares: 0, ..Limits::default() }, Limits { max_uncommitted_bytes: 1, ..Limits::default() }] {
        let server = Server::start_with(limits);
        let client = server.client("device.json");
        client.enrol(&server.url, &server.code(), "Test laptop").unwrap();
        let mut workflow = reviewed("note", &[("report.txt", b"bytes")], None);
        assert_eq!(service_code(client.upload(&mut workflow, &mut counter())), Some(ErrorCode::RateLimited));
    }
}

#[test]
fn a_reviewed_share_uploads_and_a_recipient_opens_it() {
    let (_server, client) = sender();
    let mut password_rng = counter();
    let password = password::generate(&mut password_rng).unwrap();

    // One byte past the part size, so the large file rides two upload parts.
    let big = vec![7u8; PART_BYTES as usize + 1];
    let mut workflow = reviewed("quarterly numbers", &[("small.txt", b"hello"), ("big.bin", &big)], Some(password.clone()));

    let mut rng = counter();
    let shared = client.upload(&mut workflow, &mut rng).unwrap();
    assert!(matches!(workflow.stage(), Stage::Ready(_)), "the workflow is ready after upload");

    let out = tempfile::tempdir().unwrap();
    let opened = open(shared.link(), Some(&password), out.path()).unwrap();
    assert_eq!(opened.note, "quarterly numbers");
    assert!(opened.completed, "the service confirmed the open");
    assert_eq!(opened.files.len(), 2);
    assert!(opened.files.iter().all(|path| path.starts_with(out.path())));
    assert_eq!(std::fs::read(&opened.files[0]).unwrap(), b"hello".as_slice());
    assert_eq!(std::fs::read(&opened.files[1]).unwrap(), big.as_slice(), "the large file arrives over two parts");

    let list = client.list().unwrap();
    assert_eq!(list.shares.len(), 1);
    assert_eq!(list.shares[0].share_id, shared.share_id);
}

#[test]
fn a_password_share_refuses_to_open_without_the_password() {
    let (_server, client) = sender();
    let mut password_rng = counter();
    let password = password::generate(&mut password_rng).unwrap();
    let mut workflow = reviewed("note", &[("file.txt", b"content")], Some(password));
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let out = tempfile::tempdir().unwrap();
    let error = open(shared.link(), None, out.path()).unwrap_err();
    assert!(matches!(error, ClientError::PasswordRequired), "{error:?}");
    assert!(is_empty(out.path()), "nothing was written without the password");
}

#[test]
fn a_wrong_password_is_a_wrong_proof_and_writes_nothing() {
    let (_server, client) = sender();
    let mut password_rng = counter();
    let password = password::generate(&mut password_rng).unwrap();
    let mut workflow = reviewed("note", &[("file.txt", b"content")], Some(password));
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let wrong = Password::new("not the password").unwrap();
    let out = tempfile::tempdir().unwrap();
    let error = open(shared.link(), Some(&wrong), out.path()).unwrap_err();
    assert!(matches!(&error, ClientError::Service { code: ErrorCode::WrongProof, attempts_remaining: Some(_) }), "{error:?}");
    assert!(is_empty(out.path()), "nothing was written");
}

#[test]
fn a_read_once_share_opens_once_only() {
    let (_server, client) = sender();
    let mut workflow = reviewed("note", &[("file.txt", b"content")], None);
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let first = tempfile::tempdir().unwrap();
    let opened = open(shared.link(), None, first.path()).unwrap();
    assert_eq!(opened.files.len(), 1);

    let second = tempfile::tempdir().unwrap();
    let error = open(shared.link(), None, second.path()).unwrap_err();
    assert!(error.code().is_some(), "the service refused the second open: {error:?}");
    assert!(is_empty(second.path()), "nothing was written");
}

#[test]
fn a_hostile_name_is_sanitised_inside_the_output_folder() {
    let (_server, client) = sender();
    let mut workflow = reviewed("note", &[("../evil.txt", b"content")], None);
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let out = tempfile::tempdir().unwrap();
    let opened = open(shared.link(), None, out.path()).unwrap();
    assert_eq!(opened.files.len(), 1);
    assert!(opened.files[0].starts_with(out.path()), "the file stays inside the output folder");
    assert_eq!(std::fs::read(&opened.files[0]).unwrap(), b"content");
    assert_eq!(out.path().read_dir().unwrap().count(), 1, "only the written file is there, no temporary left");
    assert!(!out.path().parent().unwrap().join("evil.txt").exists(), "no file escaped the output folder");
}

#[test]
fn an_existing_file_is_never_overwritten() {
    let (_server, client) = sender();
    // The clashing name is the second file, so the first must not be written either.
    let mut workflow = reviewed("note", &[("first.txt", b"first"), ("report.txt", b"content")], None);
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let out = tempfile::tempdir().unwrap();
    std::fs::write(out.path().join("report.txt"), b"keep me").unwrap();
    let error = open(shared.link(), None, out.path()).unwrap_err();
    assert!(matches!(error, ClientError::Output(ErrorKind::AlreadyExists)), "{error:?}");
    assert_eq!(std::fs::read(out.path().join("report.txt")).unwrap(), b"keep me", "the existing file is unchanged");
    let left = out.path().read_dir().unwrap().filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(left, vec!["report.txt".to_string()], "nothing else was written, and no temporary file is left: {left:?}");
}

#[test]
fn a_temporary_name_that_is_taken_is_left_alone() {
    let (_server, client) = sender();
    let mut workflow = reviewed("note", &[("report.txt", b"content")], None);
    let shared = client.upload(&mut workflow, &mut counter()).unwrap();

    let out = tempfile::tempdir().unwrap();
    let taken = out.path().join(".report.txt.0.part");
    std::fs::write(&taken, b"not ours").unwrap();
    let error = open(shared.link(), None, out.path()).unwrap_err();
    assert!(matches!(error, ClientError::Output(ErrorKind::AlreadyExists)), "{error:?}");
    assert_eq!(std::fs::read(&taken).unwrap(), b"not ours", "a file the bridge did not create is untouched");
    assert!(!out.path().join("report.txt").exists(), "nothing was written");
}
