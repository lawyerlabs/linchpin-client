//! The CLI and MCP against a real `ee/services/share` on loopback (spec §13, step 4 gate). Synthetic
//! data only. Every test passes its own credential path through `Io` or the tools; the process
//! environment is never touched, so tests run in parallel.

use linchpin_share_cli::args;
use linchpin_share_cli::cli::{self, Io};
use linchpin_share_server::config::Limits;
use linchpin_share_server::http::{Network, serve};
use linchpin_share_server::store::Store;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(feature = "mcp")]
mod mcp;

struct Server {
    url: String,
    store: Store,
    dir: tempfile::TempDir,
    /// Keeps the service running until the test ends.
    _runtime: tokio::runtime::Runtime,
}

impl Server {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(linchpin_share_server::clock::SystemClock);
        let store = Store::open_in_memory(&dir.path().join("blobs"), clock.clone(), Limits::default())
            .unwrap()
            .with_plan_authority("3f2504e0-4f89-41d3-9a0c-0305e82c3301".to_owned(), Default::default())
            .unwrap();
        store.provision_free_plan("3f2504e0-4f89-41d3-9a0c-0305e82c3301").unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        runtime.spawn(serve(store.clone(), Network::default(), listener));
        Self { url, store, dir, _runtime: runtime }
    }

    /// A fresh single-use enrolment code for a new sender.
    fn code(&self) -> String {
        let sender = self.store.add_sender("Test Sender", "sender@example.test").unwrap();
        self.store.create_enrol_code(&sender).unwrap().code
    }
}

/// What one CLI run printed, and its exit code.
#[derive(Debug)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Runs the CLI in process with in-memory streams and a credential file in `home`.
fn run_cli(arguments: &[&str], stdin: &str, credentials: &Path) -> Run {
    let parsed: Vec<String> = arguments.iter().map(|word| word.to_string()).collect();
    let command = args::parse(&parsed).unwrap();
    let mut input = Cursor::new(stdin.to_owned());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut io = Io { stdin: &mut input, stdout: &mut stdout, stderr: &mut stderr, credentials: credentials.to_path_buf() };
    let code = cli::run(command, &mut io);
    Run { code, stdout: String::from_utf8(stdout).unwrap(), stderr: String::from_utf8(stderr).unwrap() }
}

/// Enrols the credential file in `home` with a fresh code, reading the code from stdin.
fn enrol(server: &Server, credentials: &Path) -> Run {
    run_cli(&["enrol", "--server", &server.url, "--code", "-"], &format!("{}\n", server.code()), credentials)
}

/// A sender enrolled through the CLI.
fn sender() -> (Server, PathBuf) {
    let server = Server::start();
    let credentials = server.dir.path().join("device.json");
    let run = enrol(&server, &credentials);
    assert_eq!(run.code, 0, "enrol failed: {}", run.stderr);
    (server, credentials)
}

fn line_starting_with(text: &str, prefix: &str) -> Option<String> {
    text.lines().find(|line| line.starts_with(prefix)).map(|line| line[prefix.len()..].to_owned())
}

#[test]
fn enrol_create_and_open_round_trip_through_the_cli() {
    let (server, credentials) = sender();
    let file = server.dir.path().join("report.txt");
    std::fs::write(&file, b"quarterly attachment").unwrap();

    let created = run_cli(&["create", "--note", "quarterly numbers", "--file", file.to_str().unwrap(), "--yes"], "", &credentials);
    assert_eq!(created.code, 0, "create failed: {}", created.stderr);
    let link = line_starting_with(&created.stdout, "Link: ").unwrap_or_default();
    let password = line_starting_with(&created.stdout, "Password: ").unwrap_or_default();
    assert!(link.contains('#'), "the link line holds a link: {created:?}");
    assert!(link.starts_with(&server.url), "the link points at the enrolled server");
    assert!(!password.is_empty(), "a generated password is shown: {created:?}");

    // The recipient reads the link and the password from standard input.
    let out = tempfile::tempdir().unwrap();
    let opened = run_cli(&["open", "-", "--out", out.path().to_str().unwrap(), "--password-prompt"], &format!("{link}\n{password}\n"), &credentials);
    assert_eq!(opened.code, 0, "open failed: {}", opened.stderr);
    assert_eq!(opened.stdout.trim_end(), "quarterly numbers");
    let saved: Vec<String> = opened.stderr.lines().filter(|l| l.starts_with("Saved: ")).map(|l| l["Saved: ".len()..].to_owned()).collect();
    assert_eq!(saved.len(), 1, "one file is saved: {}", opened.stderr);
    let written = Path::new(&saved[0]);
    assert!(written.starts_with(out.path()), "the file lands in the output folder");
    assert_eq!(std::fs::read(written).unwrap(), b"quarterly attachment", "the file bytes match");
}

#[test]
fn create_without_a_password_shows_the_soft_warning() {
    let (_server, credentials) = sender();
    let run = run_cli(&["create", "--note", "hello", "--no-password", "--yes"], "", &credentials);
    assert_eq!(run.code, 0, "create failed: {}", run.stderr);
    assert!(
        run.stderr.contains(
            "Without a password, email security scanners may open this message before your recipient, and your email provider can read it."
        ),
        "the spec §9.4 warning is on stderr: {}",
        run.stderr
    );
}

#[test]
fn create_without_yes_and_answer_n_uploads_nothing() {
    let (server, credentials) = sender();
    let run = run_cli(&["create", "--note", "hello"], "n\n", &credentials);
    assert_eq!(run.code, 1, "a refused upload fails: {}", run.stderr);
    assert!(run.stderr.contains("Cancelled. Nothing was uploaded."), "{}", run.stderr);
    let client = linchpin_share_client::Client::new(linchpin_share_client::CredentialFile::new(credentials));
    assert_eq!(client.list().unwrap().shares.len(), 0, "nothing was uploaded");
    let _ = server;
}

#[test]
fn open_without_the_needed_password_fails_and_leaks_nothing() {
    let (_server, credentials) = sender();
    let created = run_cli(&["create", "--note", "secret note", "--yes"], "", &credentials);
    assert_eq!(created.code, 0, "create failed: {}", created.stderr);
    let link = line_starting_with(&created.stdout, "Link: ").unwrap_or_default();
    assert!(!link.is_empty());

    let out = tempfile::tempdir().unwrap();
    let run = run_cli(&["open", "-", "--out", out.path().to_str().unwrap()], &format!("{link}\n"), &credentials);
    assert_eq!(run.code, 1, "a missing password fails");
    assert!(run.stderr.contains("This message needs a password. Run again with --password-prompt."), "{}", run.stderr);
    assert_eq!(out.path().read_dir().unwrap().count(), 0, "nothing was written");
    assert!(!run.stdout.contains(&link) && !run.stderr.contains(&link), "a failing open never echoes the link");
}
