//! Synthetic fixture-only process tests for capture-mcp.
//!
//! Distinct database fixtures only prove which file was opened; they are
//! NOT staff authorization. Admission here uses the existing
//! policy/credential env contract only.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SCHEMA: &str = "
CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at TEXT NOT NULL, stopped_at TEXT, status TEXT NOT NULL, consent_shown_at TEXT);
CREATE TABLE transcripts (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, text TEXT NOT NULL, created_at TEXT NOT NULL);
CREATE VIRTUAL TABLE transcripts_fts USING fts5(text, content='transcripts', content_rowid='id');
CREATE TRIGGER transcripts_ai AFTER INSERT ON transcripts BEGIN
    INSERT INTO transcripts_fts(rowid, text) VALUES (new.id, new.text);
END;
";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("capture-mcp-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_fixture(path: &Path, session: &str, text: &str) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.execute("INSERT INTO sessions (id, started_at, status) VALUES (?1, '2026-01-01T00:00:00Z', 'stopped')", rusqlite::params![session]).unwrap();
    conn.execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, '2026-01-01T00:00:01Z')", rusqlite::params![session, text])
        .unwrap();
}

fn allowed(db: &Path) -> Vec<(&'static str, String)> {
    vec![("CAPTURE_DB", db.to_string_lossy().into_owned()), ("CAPTURE_MCP_POLICY", "enabled".into()), ("CAPTURE_MCP_CREDENTIAL_VERIFIED", "1".into())]
}

fn run_with(cwd: &Path, pairs: &[(&str, String)], input: &str) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_capture-mcp"));
    cmd.current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default());
    for (k, v) in pairs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    let write = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    // A rejected process may exit before the parent writes the request.
    if let Err(error) = write {
        assert!(!output.status.success() && error.kind() == std::io::ErrorKind::BrokenPipe, "{error}");
    }
    output
}

#[test]
fn denied_admission_produces_no_protocol_output() {
    let dir = temp_dir("denied");
    let db = dir.join("absent.sqlite");
    let out = run_with(
        &dir,
        &[
            ("CAPTURE_DB", db.to_string_lossy().into_owned()),
            ("CAPTURE_MCP_POLICY", "disabled".into()),
            ("CAPTURE_MCP_CREDENTIAL_VERIFIED", "1".into()),
        ],
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
    );
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "stdout must be empty: {:?}", out.stdout);
    assert!(!db.exists(), "denied start must not create a database");
}

#[test]
fn missing_admission_produces_no_protocol_output() {
    let dir = temp_dir("missing");
    let db = dir.join("absent.sqlite");
    let out = run_with(&dir, &[("CAPTURE_DB", db.to_string_lossy().into_owned())], "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!db.exists());
}

#[test]
fn missing_db_path_refuses_without_default() {
    let dir = temp_dir("nodflt");
    let out = run_with(
        &dir,
        &[("CAPTURE_MCP_POLICY", "enabled".into()), ("CAPTURE_MCP_CREDENTIAL_VERIFIED", "1".into())],
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
    );
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!dir.join("capture.sqlite").exists(), "no silent ./capture.sqlite");
}

#[test]
fn absent_path_cannot_create_database() {
    let dir = temp_dir("absent");
    let db = dir.join("nope.sqlite");
    let pairs: Vec<(String, String)> = allowed(&db).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let refs: Vec<(&str, String)> = pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let out = run_with(&dir, &refs, "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(!db.exists());
}

#[test]
fn tools_list_is_exactly_three_and_search_is_fixture_scoped_and_readonly() {
    let dir = temp_dir("fixture");
    let db_a = dir.join("a.sqlite");
    let db_b = dir.join("b.sqlite");
    make_fixture(&db_a, "sess-a", "alpha uniquephrase here");
    make_fixture(&db_b, "sess-b", "beta otherphrase only");
    let before = std::fs::read(&db_a).unwrap();

    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"capture_search\",\"arguments\":{\"phrase\":\"uniquephrase\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"capture_search\",\"arguments\":{\"phrase\":\"otherphrase\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"capture_get_transcript\",\"arguments\":{\"session_id\":\"sess-a\"}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"capture_list_sessions\",\"arguments\":{}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"bogus\",\"arguments\":{}}}\n",
    );
    let pairs: Vec<(String, String)> = allowed(&db_a).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let refs: Vec<(&str, String)> = pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let out = run_with(&dir, &refs, input);
    assert!(out.status.success(), "stderr: {:?}", String::from_utf8_lossy(&out.stderr));

    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 6);

    let names: Vec<&str> = lines[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["capture_search", "capture_get_transcript", "capture_list_sessions"]);

    let search_a = lines[1]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(search_a.contains("sess-a") && search_a.contains("alpha"));
    assert!(lines[2]["result"]["content"][0]["text"].as_str().unwrap().is_empty(), "must not see fixture B");
    assert_eq!(lines[3]["result"]["content"][0]["text"], "alpha uniquephrase here");
    assert_eq!(lines[4]["result"]["content"][0]["text"], "sess-a");
    assert!(lines[5]["result"]["error"]["code"].as_str().unwrap() == "unknown_tool");

    assert_eq!(std::fs::read(&db_a).unwrap(), before, "fixture bytes must not change");
    assert!(!dir.join("capture.sqlite").exists());
}
