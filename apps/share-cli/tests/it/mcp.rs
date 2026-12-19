//! The MCP tools against a real service (spec §9.3): `share.create` stays unavailable (ADR 0007),
//! `share.open` never writes outside the write root, and `serve` refuses a missing root.

use super::*;
use linchpin_share_cli::mcp::{self, Tools};
use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};

/// The single text block of a tool result.
fn text(result: &serde_json::Value) -> &str {
    result["content"][0]["text"].as_str().unwrap_or_default()
}

/// Uploads one file through the client so a test holds a real link.
fn uploaded_link(credentials: &Path, password: &str) -> String {
    let client = linchpin_share_client::Client::new(linchpin_share_client::CredentialFile::new(credentials.to_path_buf()));
    let mut workflow = Workflow::new();
    workflow.set_note("mcp note").unwrap();
    workflow.add_file(SourceFile { name: "m.txt".into(), media_type: "application/octet-stream".into(), bytes: b"mcp bytes".to_vec() }).unwrap();
    workflow
        .set_options(Options {
            expires_in_secs: 3600,
            read_once: true,
            password: Some(linchpin_share_workflow::keys::Password::new(password).unwrap()),
        })
        .unwrap();
    workflow.review(1 << 20).unwrap();
    let shared = client.upload(&mut workflow, &mut linchpin_share_workflow::os_random).unwrap();
    shared.link().to_owned()
}

#[test]
fn user_facing_mcp_text_uses_the_spaced_product_name() {
    let root = tempfile::tempdir().unwrap();
    let mut tools = mcp::tools(PathBuf::from("synthetic-credentials.json"), root.path().canonicalize().unwrap());
    let instructions = tools.instructions();
    assert!(instructions.contains("Linchpin Share"), "{instructions}");
    assert!(!instructions.contains("LinchpinShare"), "{instructions}");
    let listed = serde_json::to_string(&tools.list()).unwrap();
    assert!(listed.contains("Linchpin Share link"), "{listed}");
    assert!(!listed.contains("LinchpinShare"), "{listed}");
}

#[test]
fn share_create_is_unavailable_and_uploads_nothing() {
    let (_server, credentials) = sender();
    let write_root = tempfile::tempdir().unwrap();
    let mut tools = mcp::tools(credentials.to_path_buf(), write_root.path().canonicalize().unwrap());

    let result = tools.call("share.create", &serde_json::json!({}));
    assert_eq!(result["isError"], serde_json::json!(true), "create reports an error result: {result}");
    assert!(text(&result).contains("unavailable"), "the message says why: {}", text(&result));

    let client = linchpin_share_client::Client::new(linchpin_share_client::CredentialFile::new(credentials.to_path_buf()));
    assert_eq!(client.list().unwrap().shares.len(), 0, "nothing was uploaded");
}

#[test]
fn share_open_refuses_an_out_path_that_escapes_the_write_root() {
    let (server, credentials) = sender();
    let outside = tempfile::tempdir().unwrap();
    let write_root = tempfile::tempdir().unwrap();
    let link = uploaded_link(&credentials, "open sesame");
    let mut tools = mcp::tools(credentials.to_path_buf(), write_root.path().canonicalize().unwrap());

    for out in ["../escaped", outside.path().to_str().unwrap()] {
        let result = tools.call("share.open", &serde_json::json!({ "link": link, "out": out }));
        assert_eq!(result["isError"], serde_json::json!(true), "`{out}` is refused: {result}");
        assert!(!text(&result).contains(&link), "the refusal never echoes the link");
    }
    assert_eq!(outside.path().read_dir().unwrap().count(), 0, "nothing was written outside the write root");
    assert_eq!(write_root.path().read_dir().unwrap().count(), 0, "nothing was written inside either");
    let _ = server;
}

#[test]
fn share_open_writes_a_relative_out_folder_inside_the_write_root() {
    let (server, credentials) = sender();
    let write_root = tempfile::tempdir().unwrap();
    let link = uploaded_link(&credentials, "open sesame");
    let mut tools = mcp::tools(credentials.to_path_buf(), write_root.path().canonicalize().unwrap());

    let result = tools.call("share.open", &serde_json::json!({ "link": link, "out": "inbox", "password": "open sesame" }));
    assert!(result.get("isError").is_none(), "the open succeeds: {result}");
    let reported: serde_json::Value = serde_json::from_str(text(&result)).unwrap();
    assert_eq!(reported["note"], serde_json::json!("mcp note"));

    let folder = write_root.path().join("inbox");
    let written: Vec<_> = folder.read_dir().unwrap().collect();
    assert_eq!(written.len(), 1, "one file lands in the folder: {written:?}");
    assert_eq!(std::fs::read(folder.join("m.txt")).unwrap(), b"mcp bytes", "the file bytes match");
    let _ = server;
}

#[test]
fn serve_refuses_to_start_without_both_roots() {
    let (_server, credentials) = sender();
    let root = tempfile::tempdir().unwrap();
    let existing = root.path().join("present");
    std::fs::create_dir(&existing).unwrap();

    assert!(mcp::serve(&root.path().join("missing"), &existing, credentials.clone()).is_err());
    assert!(mcp::serve(&existing, &root.path().join("missing"), credentials).is_err());
}

#[cfg(unix)]
#[test]
fn a_symlink_inside_the_write_root_cannot_redirect_downloads() {
    let (server, credentials) = sender();
    let outside = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("redirect")).unwrap();
    let link = uploaded_link(&credentials, "separate channel password");
    let mut tools = mcp::tools(credentials.clone(), root.path().canonicalize().unwrap());
    let result = tools.call(
        "share.open",
        &serde_json::json!({
            "link": link, "out": "redirect/nested", "password": "separate channel password"
        }),
    );
    assert_eq!(result["isError"], true);
    assert_eq!(outside.path().read_dir().unwrap().count(), 0, "not even a directory may escape");
    let client = linchpin_share_client::Client::new(linchpin_share_client::CredentialFile::new(credentials));
    assert_eq!(client.list().unwrap().shares[0].state, linchpin_share_workflow::wire::ShareState::Ready, "reject before consuming the share");
    drop(server);
}
