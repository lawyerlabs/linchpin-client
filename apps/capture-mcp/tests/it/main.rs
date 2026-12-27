//! Synthetic fixtures only. The binary cannot admit anyone yet (ADR 0010 has no credential
//! verifier), so process tests cover refusal and library tests cover what follows admission.

use capture_mcp::{
    admission::{Request, admit},
    roots::Roots,
    tools,
};
use linchpin_mcp_access::{AdmissionInput, CredentialKind, PolicyState};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The part of the Capture schema in `services/app/src/capture.rs` that the tools read.
const SCHEMA: &str = "
CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at TEXT NOT NULL, stopped_at TEXT, status TEXT NOT NULL, consent_shown_at TEXT);
CREATE TABLE transcripts (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, text TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE VIRTUAL TABLE transcripts_fts USING fts5(text, content='transcripts', content_rowid='id');
CREATE TRIGGER transcripts_ai AFTER INSERT ON transcripts BEGIN
    INSERT INTO transcripts_fts(rowid, text) VALUES (new.id, new.text);
END;
";

const CONTRACT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../linchpin/contracts/shared/mcp/session-admission");

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("capture-mcp-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_fixture(path: &Path, session: &str, text: &str) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.execute("INSERT INTO sessions (id, started_at, status) VALUES (?1, '2026-01-01T00:00:00Z', 'stopped')", [session]).unwrap();
    conn.execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, '2026-01-01T00:09:00Z')", [session, text]).unwrap();
}

fn root_args(read: &Path, write: &Path) -> Vec<OsString> {
    vec!["--automation-read-root".into(), read.into(), "--automation-write-root".into(), write.into()]
}

fn roots(read: &Path) -> Roots {
    Roots::from_args(root_args(read, read)).unwrap()
}

fn contract(file: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(Path::new(CONTRACT).join(file)).unwrap()).unwrap()
}

/// Runs the binary with standard input held open: returning at all shows it did not wait to read.
fn run(args: &[OsString], env: &[(&str, &str)]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_capture-mcp"))
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _open = child.stdin.take();
    child.wait_with_output().unwrap()
}

#[test]
fn launcher_cannot_admit_itself() {
    let dir = temp_dir("self-admit");
    let db = dir.join("capture.sqlite");
    make_fixture(&db, "sess-a", "privileged words");
    let env = [("CAPTURE_DB", db.to_str().unwrap()), ("CAPTURE_MCP_POLICY", "enabled"), ("CAPTURE_MCP_CREDENTIAL_VERIFIED", "1")];
    let out = run(&root_args(&dir, &dir), &env);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "no protocol output");

    // The refusal is recorded as an access event with exactly the contract's fields.
    let stderr = String::from_utf8(out.stderr).unwrap();
    let event: Value = serde_json::from_str(stderr.lines().next().unwrap()).unwrap();
    assert_eq!((&event["decision"], &event["reason"]), (&json!("unavailable"), &json!("credential_unverifiable")));
    let schema = contract("access-event.schema.json");
    let fields: Vec<&String> = event.as_object().unwrap().keys().collect();
    let mut required: Vec<&str> = schema["required"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    required.sort_unstable();
    assert_eq!(fields, required);
    assert!(!stderr.contains(dir.to_str().unwrap()), "no path in the output");
}

#[test]
fn both_roots_are_required_before_admission() {
    let dir = temp_dir("roots");
    let file = dir.join("file");
    std::fs::write(&file, "").unwrap();
    let both = root_args(&dir, &dir);
    let twice = [&both[..], &both[..2]].concat();
    for args in [&[][..], &both[..2], &both[2..], &both[..3], &twice, &root_args(&file, &dir), &root_args(&dir, &dir.join("absent"))] {
        let out = run(args, &[]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
        assert!(!String::from_utf8(out.stderr).unwrap().contains("contract_version"), "refused before admission: {args:?}");
    }
}

#[test]
fn contract_vectors() {
    for case in contract("vectors/basic.json").as_array().unwrap() {
        let credential = match case["credential_type"].as_str().unwrap() {
            "agent" => CredentialKind::Agent,
            "user" => CredentialKind::User,
            "device" => CredentialKind::Device,
            other => panic!("unknown credential type {other}"),
        };
        let policy = match (case["policy_error"].as_str(), case["mcp_access"].as_str()) {
            (Some("unreadable"), _) => PolicyState::Unreadable,
            (Some("malformed"), _) => PolicyState::Malformed,
            (None, Some("enabled")) => PolicyState::Enabled,
            (None, Some("disabled")) => PolicyState::Disabled,
            (None, None) => PolicyState::Missing,
            other => panic!("unknown policy {other:?}"),
        };
        let input = AdmissionInput { credential, credential_verified: case["credential_verified"].as_bool().unwrap(), policy };
        let (_, event) = admit(&Request { firm: "synthetic-firm", agent: "synthetic-agent", input }, chrono::Utc::now());
        assert_eq!(json!({"decision": event["decision"], "reason": event["reason"]}), case["expected"], "{}", case["name"]);
    }
}

#[test]
fn database_must_be_inside_the_read_root() {
    let dir = temp_dir("confine");
    let read = dir.join("read");
    std::fs::create_dir(&read).unwrap();
    let outside = dir.join("outside.sqlite");
    make_fixture(&outside, "sess-b", "outside words");
    let roots = roots(&read);
    assert!(roots.open_database(&outside).is_err());
    assert!(roots.open_database(&read.join("../outside.sqlite")).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, read.join("link.sqlite")).unwrap();
        assert!(roots.open_database(&read.join("link.sqlite")).is_err());
    }
    let absent = read.join("absent.sqlite");
    assert!(roots.open_database(&absent).is_err());
    assert!(!absent.exists(), "opening must not create a database");
}

/// The replies to `requests`, one JSON value per line written.
fn session(db: &Path, requests: &[Value]) -> Vec<Value> {
    let input: String = requests.iter().map(|r| format!("{r}\n")).collect();
    let mut output = Vec::new();
    tools::serve(roots(db.parent().unwrap()).open_database(db).unwrap(), input.as_bytes(), &mut output).unwrap();
    String::from_utf8(output).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn call(id: u32, name: &str, arguments: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
}

fn text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

#[test]
fn tools_are_read_only_and_search_hits_are_dated() {
    let db = temp_dir("tools").join("capture.sqlite");
    make_fixture(&db, "sess-a", "alpha follow-up call here");
    let before = std::fs::read(&db).unwrap();
    let replies = session(
        &db,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            call(2, "capture_search", json!({"phrase": "follow-up call"})),
            call(3, "capture_search", json!({"phrase": "absent\" OR alpha"})),
            call(4, "capture_get_transcript", json!({"session_id": "sess-a"})),
            call(5, "capture_list_sessions", json!({})),
        ],
    );
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["capture_search", "capture_get_transcript", "capture_list_sessions"]);
    assert!(tools.iter().all(|t| t["annotations"]["readOnlyHint"] == true));

    let hits: Value = serde_json::from_str(text(&replies[1])).unwrap();
    assert_eq!(
        hits["hits"],
        json!([{
            "session_id": "sess-a",
            "recording_started_at": "2026-01-01T00:00:00Z",
            "transcript_created_at": "2026-01-01T00:09:00Z",
            "text": "alpha follow-up call here",
        }])
    );
    let none: Value = serde_json::from_str(text(&replies[2])).unwrap();
    assert_eq!(none["hits"], json!([]), "a phrase is never query syntax");
    assert_eq!(text(&replies[3]), "alpha follow-up call here");
    assert_eq!(text(&replies[4]), "sess-a");
    assert_eq!(std::fs::read(&db).unwrap(), before, "the database must not change");
}

#[test]
fn notifications_get_no_reply_and_failures_are_errors() {
    let db = temp_dir("protocol").join("capture.sqlite");
    make_fixture(&db, "sess-a", "alpha");
    let replies = session(
        &db,
        &[
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "no/such/method"}),
            call(2, "capture_delete", json!({})),
            call(3, "capture_search", json!({})),
        ],
    );
    assert_eq!(replies.iter().map(|r| r["id"].clone()).collect::<Vec<_>>(), [1, 2, 3], "the notification has no reply");
    for (reply, code) in replies.iter().zip([-32601, -32602, -32602]) {
        assert_eq!(reply["error"]["code"], code);
        assert!(reply.get("result").is_none());
    }

    // A database without the Capture tables: the tool ran and failed, so the result says so.
    let empty = db.with_file_name("empty.sqlite");
    std::fs::write(&empty, "").unwrap();
    assert_eq!(session(&empty, &[call(1, "capture_list_sessions", json!({}))])[0]["result"]["isError"], true);
}
