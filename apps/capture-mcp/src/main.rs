//! `capture-mcp`: read-only MCP entry point over Capture transcripts.
//!
//! stdio JSON-RPC. Admission is decided by `linchpin-mcp-access` BEFORE the
//! protocol loop; a denied/unavailable verdict exits without serving.
//! Env: CAPTURE_DB (sqlite path, required — no default), CAPTURE_MCP_POLICY
//! (enabled|disabled|missing|...), CAPTURE_MCP_CREDENTIAL_VERIFIED (1|0).
//! Tools: capture_search, capture_get_transcript, capture_list_sessions —
//! read-only only. The database is opened read-only and never created.
//!
//! No timestamp metadata is added this round: existing response fields are
//! preserved exactly, so there is no started/stopped/created timestamp to
//! misread as an offset within a transcript.
//!
//! Root-enforcement gap (recorded, not fixed here): AGENTS.md rule 18
//! requires agent entry points to refuse without `--automation-read-root`
//! and `--automation-write-root`. No such enforcement exists for this
//! binary yet, and this increment does not add a launcher, root choice, or
//! staff identity. Tests therefore exercise only synthetic fixtures and do
//! not treat distinct database fixtures as staff authorization.

#![forbid(unsafe_code)]

use linchpin_mcp_access::{AdmissionInput, CredentialKind, Decision, PolicyState, decide};
use rusqlite::{Connection, OpenFlags, params};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

fn policy_from_env() -> PolicyState {
    match std::env::var("CAPTURE_MCP_POLICY").as_deref() {
        Ok("enabled") => PolicyState::Enabled,
        Ok("disabled") => PolicyState::Disabled,
        Ok("stale") => PolicyState::Stale,
        Ok("malformed") => PolicyState::Malformed,
        Ok("unreadable") => PolicyState::Unreadable,
        Ok("unknown") => PolicyState::UnknownValue,
        _ => PolicyState::Missing,
    }
}

fn admit() -> Result<(), String> {
    let verdict = decide(AdmissionInput {
        credential: CredentialKind::Agent,
        credential_verified: std::env::var("CAPTURE_MCP_CREDENTIAL_VERIFIED").as_deref() == Ok("1"),
        policy: policy_from_env(),
    });
    if verdict.decision == Decision::Allowed { Ok(()) } else { Err(format!("admission {}: {}", verdict.decision.as_str(), verdict.reason.0)) }
}

/// Explicit database path only. No silent default: an unset or empty
/// `CAPTURE_DB` refuses to start rather than opening `./capture.sqlite`.
fn resolve_db_path() -> Result<PathBuf, String> {
    match std::env::var("CAPTURE_DB") {
        Ok(p) if !p.trim().is_empty() => Ok(PathBuf::from(p)),
        _ => Err("CAPTURE_DB is required (no default database path)".to_string()),
    }
}

/// Open read-only, without creating the file. An absent path errors and
/// leaves no file behind; `query_only` is defence in depth against writes.
fn open_readonly(path: &std::path::Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "capture database could not be opened read-only".to_string())?;
    conn.execute_batch("PRAGMA query_only = ON").map_err(|_| "capture database could not be opened read-only".to_string())?;
    Ok(conn)
}

fn error_result(code: &str, message: &str) -> serde_json::Value {
    serde_json::json!({"error": {"code": code, "message": message}})
}

fn text_result(text: String) -> serde_json::Value {
    serde_json::json!({"content": [{"type": "text", "text": text}]})
}

fn tool_result(conn: &Connection, name: &str, args: &serde_json::Value) -> serde_json::Value {
    match name {
        "capture_search" => {
            let phrase = args.get("phrase").and_then(|v| v.as_str()).unwrap_or("");
            if phrase.is_empty() {
                return text_result(String::new());
            }
            let mut stmt = match conn
                .prepare("SELECT t.session_id, t.text FROM transcripts_fts f JOIN transcripts t ON t.id = f.rowid WHERE transcripts_fts MATCH ?1")
            {
                Ok(s) => s,
                Err(_) => return error_result("query_failed", "search query failed"),
            };
            let rows = stmt
                .query_map(params![phrase], |r| Ok(format!("{}: {}", r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .and_then(|it| it.collect::<Result<Vec<_>, _>>());
            match rows {
                Ok(v) => text_result(v.join("\n")),
                Err(_) => error_result("query_failed", "search query failed"),
            }
        }
        "capture_get_transcript" => {
            let id = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
            match conn
                .query_row("SELECT text FROM transcripts WHERE session_id = ?1 ORDER BY id DESC LIMIT 1", params![id], |r| r.get::<_, String>(0))
            {
                Ok(text) => text_result(text),
                Err(rusqlite::Error::QueryReturnedNoRows) => text_result("(no transcript)".into()),
                Err(_) => error_result("query_failed", "transcript query failed"),
            }
        }
        "capture_list_sessions" => {
            let mut stmt = match conn.prepare("SELECT id FROM sessions ORDER BY started_at DESC") {
                Ok(s) => s,
                Err(_) => return error_result("query_failed", "session list query failed"),
            };
            match stmt.query_map([], |r| r.get::<_, String>(0)).and_then(|it| it.collect::<Result<Vec<_>, _>>()) {
                Ok(v) => text_result(v.join("\n")),
                Err(_) => error_result("query_failed", "session list query failed"),
            }
        }
        _ => error_result("unknown_tool", "unknown tool"),
    }
}

fn tools_list() -> serde_json::Value {
    serde_json::json!({"tools": [
        {"name": "capture_search", "description": "Search transcripts by phrase", "inputSchema": {"type": "object", "properties": {"phrase": {"type": "string"}}}},
        {"name": "capture_get_transcript", "description": "Get verbatim transcript by session id", "inputSchema": {"type": "object", "properties": {"session_id": {"type": "string"}}}},
        {"name": "capture_list_sessions", "description": "List recent session ids", "inputSchema": {"type": "object"}}
    ]})
}

fn run() -> Result<(), String> {
    // Fail-closed admission before opening anything or reading STDIO.
    admit()?;
    let db_path = resolve_db_path()?;
    let conn = open_readonly(&db_path)?;
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let result = match method {
            "initialize" => {
                serde_json::json!({"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "capture-mcp", "version": "0.1.0"}})
            }
            "tools/list" => tools_list(),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(serde_json::json!({}));
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(serde_json::json!({}));
                tool_result(&conn, name, &args)
            }
            _ => serde_json::json!({"error": "method not found"}),
        };
        let resp = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
        if writeln!(stdout, "{resp}").is_err() || stdout.flush().is_err() {
            break;
        }
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("capture-mcp: {e}");
        std::process::exit(1);
    }
}
