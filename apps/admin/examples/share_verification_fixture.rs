//! Runs the original synthetic Share verification file through a disposable loopback instance.

use linchpin_admin::{SyntheticShareResult, ai_activity::ActivityReadError, ui::AdminApp};
use linchpin_share_client::{Client, CredentialFile, share::open};
use linchpin_share_server::{
    clock::SystemClock,
    config::Limits,
    http::{Network, serve},
    store::Store,
};
use linchpin_share_workflow::{
    manifest::MAX_TOTAL,
    os_random,
    workflow::{SourceFile, Workflow},
};
use std::{fs, io, process::ExitCode, sync::Arc};

const TEST_FILE: &[u8] = b"Linchpin Share Admin verification fixture.\n";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => {
            println!("Synthetic fixture. No firm services contacted.");
            let outcome = verify();
            let result = match outcome {
                Ok(result) => {
                    println!("{}", result.label());
                    result == SyntheticShareResult::RecipientVerified
                }
                Err(_) => {
                    eprintln!("The synthetic service could not be reached.");
                    false
                }
            };
            println!("Last successful Share backup: Unverified");
            println!("Last verified Share restore: Unverified");
            if result { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        (Some("--window"), None) => {
            let result = eframe::run_native(
                "Linchpin Admin",
                eframe::NativeOptions::default(),
                Box::new(|cc| {
                    let mut app = AdminApp::install(&cc.egui_ctx, None)?;
                    app.set_synthetic_share_check(verify);
                    Ok(Box::new(app))
                }),
            );
            if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        _ => ExitCode::from(2),
    }
}

fn verify() -> Result<SyntheticShareResult, ActivityReadError> {
    // Keep raw service errors, links, and credentials out of the terminal and the UI.
    run_fixture().map_err(|_| ActivityReadError::Transport)
}

fn run_fixture() -> Result<SyntheticShareResult, Box<dyn std::error::Error>> {
    const DEPLOYMENT: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_memory(&dir.path().join("blobs"), Arc::new(SystemClock), Limits::default())
        .map_err(|_| io::Error::other("could not open fixture storage"))?
        .with_plan_authority(DEPLOYMENT.to_owned(), Default::default())
        .map_err(|_| io::Error::other("could not bind fixture plan"))?;
    store.provision_free_plan(DEPLOYMENT).map_err(|_| io::Error::other("could not provision fixture plan"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let origin = format!("http://{}", listener.local_addr()?);
    let sender =
        store.add_sender("Synthetic Share sender", "share-fixture@example.test").map_err(|_| io::Error::other("could not prepare fixture sender"))?;
    let code = store.create_enrol_code(&sender).map_err(|_| io::Error::other("could not prepare fixture enrolment"))?.code;
    let service = runtime.spawn(serve(store, Network::default(), listener));

    let client = Client::new(CredentialFile::new(dir.path().join("sender.json")));
    client.enrol(&origin, &code, "Synthetic verification device")?;
    let result = receive_test_file(&client, dir.path());
    service.abort();
    Ok(if result.is_ok() { SyntheticShareResult::RecipientVerified } else { SyntheticShareResult::RecipientFailed })
}

fn receive_test_file(client: &Client, root: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut draft = Workflow::new();
    draft.add_file(SourceFile { name: "share-verification.txt".into(), media_type: "text/plain".into(), bytes: TEST_FILE.to_vec() })?;
    draft.review(MAX_TOTAL)?;
    let shared = client.upload(&mut draft, &mut os_random)?;

    let output = root.join("received");
    fs::create_dir(&output)?;
    let received = open(shared.link(), None, &output)?;
    let [file] = received.files.as_slice() else {
        return Err(io::Error::other("unexpected number of files").into());
    };
    if !received.completed || fs::read(file)? != TEST_FILE {
        return Err(io::Error::other("the recipient file was not verified").into());
    }
    Ok(())
}
