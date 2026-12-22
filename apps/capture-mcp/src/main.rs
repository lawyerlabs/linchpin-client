//! `capture-mcp`: read-only MCP entry point over Capture transcripts.
//!
//! stdio JSON-RPC. Admission is decided by `linchpin-mcp-access` BEFORE the
//! protocol loop; a denied/unavailable verdict exits without serving.
//! Env: CAPTURE_DB (sqlite path), CAPTURE_MCP_POLICY (enabled|disabled|missing|...),
//! CAPTURE_MCP_CREDENTIAL_VERIFIED (1|0). Tools: capture_search,
//! capture_get_transcript, capture_list_sessions — read-only only.

#![forbid(unsafe_code)]

use linchpin_mcp_access::{decide, AdmissionInput, CredentialKind, Decision, PolicyState};
use rusqlite::{params, Connection};
use std::io::{self, BufRead, Write};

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
    if verdict.decision == Decision::Allowed {
        Ok(())
    } else {
        Err(format!("admission {}: {}", verdict.decision.as_str(), verdict.reason.0))
    }
}

fn tool_result(conn: &Connection, name: &str, args: &serde_json::Value) -> serde_json::Value {
    let text = match name {
        "capture_search" => {
            let phrase = args.get("phrase").and_then(|v| v.as_str()).unwrap_or("");
            let mut stmt = conn
                .prepare("SELECT t.session_id, t.text FROM transcripts_fts f JOIN transcripts t ON t.id = f.rowid WHERE transcripts_fts MATCH ?1")
                .expect("fts5 query");
            let rows = stmt
                .query_map(params![phrase], |r| Ok(format!("{}: {}", r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .expect("fts5 rows")
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default()
                .join("\n");
            rows
        }
        "capture_get_transcript" => {
            let id = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
            conn.query_row(
                "SELECT text FROM transcripts WHERE session_id = ?1 ORDER BY id DESC LIMIT 1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_else(|_| "(no transcript)".into())
        }
        "capture_list_sessions" => {
            let mut stmt = conn.prepare("SELECT id FROM sessions ORDER BY started_at DESC").expect("list");
            stmt.query_map([], |r| r.get::<_, String>(0))
                .expect("list rows")
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default()
                .join("\n")
        }
        _ => return serde_json::json!({"error": "unknown tool"}),
    };
    serde_json::json!({"content": [{"type": "text", "text": text}]})
}

const TOOLS: &str = r#"[{"name":"capture_search","description":"Search transcripts by phrase","inputSchema":{"type":"object","properties":{"phrase":{"type":"string"}}}},
{"name":"capture_get_transcript","description":"Get verbatim transcript by session id","inputSchema":{"type":"object","properties":{"session_id":{"type":"string"}}}},
{"name":"capture_list_sessions","description":"List recent session ids","inputSchema":{"type":"object"}}]"#;

fn main() {
    if let Err(e) = admit() {
        eprintln!("capture-mcp: {e}");
        std::process::exit(1);
    }
    let db_path = std::env::var("CAPTURE_DB").unwrap_or_else(|_| "capture.sqlite".into());
    let conn = Connection::open(&db_path).expect("open capture db");
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let result = match method {
            "initialize" => serde_json::json!({"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "capture-mcp", "version": "0.1.0"}}),
            "tools/list" => serde_json::json!({"tools": serde_json::from_str::<serde_json::Value>(TOOLS).unwrap()}),
            "tools/call" => {
                let params = req.get("params").cloned().unwrap_or(serde_json::json!({}));
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(serde_json::json!({}));
                tool_result(&conn, name, &args)
            }
            _ => serde_json::json!({"error": "method not found"}),
        };
        let resp = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
        let _ = writeln!(stdout, "{resp}");
        let _ = stdout.flush();
    }
}
