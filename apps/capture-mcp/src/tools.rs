//! The three read-only tools, on the shared MCP server.
//!
//! They read the plain database of the trial. The recordings that Linchpin Web makes are encrypted
//! (ADR 0022, 2026-12-24 amendment), and these tools cannot open them.

use craft_mcp_server::{Effect, Info, Server, Tools, object, string, text_result, tool};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// Longest accepted request line; phrases and session ids are far below it.
const MAX_LINE: usize = 1 << 20;

/// Serve MCP until `input` closes. The caller has already admitted the session.
pub fn serve(database: Connection, input: impl BufRead, output: impl Write) -> std::io::Result<()> {
    let info = Info { name: "capture-mcp", title: "Linchpin Capture", version: env!("CARGO_PKG_VERSION"), max_line: MAX_LINE };
    Server::new(info, CaptureTools { database }).serve(input, output)
}

struct CaptureTools {
    database: Connection,
}

impl Tools for CaptureTools {
    fn instructions(&self) -> String {
        "Read-only access to Linchpin Capture transcripts: search, read one transcript, list sessions. Nothing can be recorded, changed or deleted."
            .into()
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool(
                "capture_search",
                "Search transcripts",
                "Search transcripts for an exact phrase. Returns JSON: each hit has the session id, when its recording started, when its transcript was created, and the transcript text. Both times are for the whole session; the position of the phrase within the recording is not stored.",
                object(json!({"phrase": string("The words to find, in order")}), &["phrase"]),
                Effect::ReadOnly,
            ),
            tool(
                "capture_get_transcript",
                "Get a transcript",
                "Get the verbatim transcript of one session",
                object(json!({"session_id": string("A session id from capture_search or capture_list_sessions")}), &["session_id"]),
                Effect::ReadOnly,
            ),
            tool("capture_list_sessions", "List sessions", "List session ids, most recent first", object(json!({}), &[]), Effect::ReadOnly),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        let argument = |key: &str| args[key].as_str().unwrap_or_default();
        let result = match name {
            "capture_search" => self.search(argument("phrase")),
            "capture_get_transcript" => self.transcript(argument("session_id")),
            "capture_list_sessions" => self.sessions(),
            _ => return text_result("unknown tool", true),
        };
        match result {
            Ok(text) => text_result(text, false),
            // SQLite's message can quote the query, so it is not passed on.
            Err(_) => text_result("the Capture database could not be read", true),
        }
    }
}

impl CaptureTools {
    fn search(&self, phrase: &str) -> rusqlite::Result<String> {
        // A quoted FTS5 string: the phrase is words to find, never query syntax.
        let quoted = format!("\"{}\"", phrase.replace('"', "\"\""));
        let mut statement = self.database.prepare(
            "SELECT t.session_id, s.started_at, t.created_at, t.text
             FROM transcripts_fts f JOIN transcripts t ON t.id = f.rowid LEFT JOIN sessions s ON s.id = t.session_id
             WHERE transcripts_fts MATCH ?1 ORDER BY t.id",
        )?;
        let hits = statement
            .query_map(params![quoted], |row| {
                Ok(json!({
                    "session_id": row.get::<_, String>(0)?,
                    "recording_started_at": row.get::<_, Option<String>>(1)?,
                    "transcript_created_at": row.get::<_, String>(2)?,
                    "text": row.get::<_, String>(3)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"hits": hits}).to_string())
    }

    fn transcript(&self, session: &str) -> rusqlite::Result<String> {
        let text = self
            .database
            .query_row("SELECT text FROM transcripts WHERE session_id = ?1 ORDER BY id DESC LIMIT 1", params![session], |row| row.get(0))
            .optional()?;
        Ok(text.unwrap_or_else(|| "(no transcript)".into()))
    }

    fn sessions(&self) -> rusqlite::Result<String> {
        let mut statement = self.database.prepare("SELECT id FROM sessions ORDER BY started_at DESC")?;
        let ids = statement.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids.join("\n"))
    }
}
