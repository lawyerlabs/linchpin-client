//! Capture local host.
//!
//! Loopback-only axum service: serves the PWA assets and owns session/audio
//! storage (SQLite + FTS5). Mic-only; no other-party audio, no cloud STT.
//! Bind `127.0.0.1` only; no session bridge in v1 (personal host).

#![forbid(unsafe_code)]

use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{delete, get, post},
};
use linchpin_stt::{TranscribeError, Transcriber};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Arc};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY, started_at TEXT NOT NULL, stopped_at TEXT,
    status TEXT NOT NULL, consent_shown_at TEXT
);
CREATE TABLE IF NOT EXISTS chunks (
    id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,
    seq INTEGER NOT NULL, path TEXT NOT NULL, duration_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS transcripts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL,
    text TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS transcripts_fts USING fts5(text, content='transcripts', content_rowid='id');
CREATE TRIGGER IF NOT EXISTS transcripts_ai AFTER INSERT ON transcripts BEGIN
    INSERT INTO transcripts_fts(rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER IF NOT EXISTS transcripts_ad AFTER DELETE ON transcripts BEGIN
    INSERT INTO transcripts_fts(transcripts_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;
";

#[derive(Clone)]
pub struct Store {
    db: Arc<std::sync::Mutex<Connection>>,
    audio_dir: PathBuf,
}

impl Store {
    pub fn open(db_path: &PathBuf, audio_dir: &PathBuf) -> Result<Self, String> {
        fs::create_dir_all(audio_dir).map_err(|e| e.to_string())?;
        let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        Ok(Self { db: Arc::new(std::sync::Mutex::new(conn)), audio_dir: audio_dir.clone() })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }

    pub fn start_session(&self, id: &str, now: &str) -> Result<(), String> {
        self.conn()
            .execute("INSERT INTO sessions (id, started_at, status) VALUES (?1, ?2, 'recording')", params![id, now])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_consent(&self, id: &str, now: &str) -> Result<(), String> {
        self.conn().execute("UPDATE sessions SET consent_shown_at = ?2 WHERE id = ?1", params![id, now]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn has_consent(&self, id: &str) -> bool {
        self.conn().query_row("SELECT consent_shown_at IS NOT NULL FROM sessions WHERE id = ?1", params![id], |r| r.get(0)).unwrap_or(false)
    }

    pub fn add_chunk(&self, session_id: &str, seq: i64, bytes: &[u8], duration_ms: i64) -> Result<(), String> {
        let path = self.audio_dir.join(format!("{session_id}-{seq}.wav"));
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        self.conn()
            .execute(
                "INSERT INTO chunks (session_id, seq, path, duration_ms) VALUES (?1, ?2, ?3, ?4)",
                params![session_id, seq, path.to_string_lossy().to_string(), duration_ms],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn chunk_bytes(&self, session_id: &str) -> Result<Vec<Vec<u8>>, String> {
        let paths: Vec<String> = {
            let guard = self.conn();
            let mut stmt = guard.prepare("SELECT path FROM chunks WHERE session_id = ?1 ORDER BY seq").map_err(|e| e.to_string())?;
            stmt.query_map(params![session_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        paths.iter().map(|p| fs::read(p).map_err(|e| e.to_string())).collect()
    }

    pub fn stop_and_transcribe<T: Transcriber + ?Sized>(&self, session_id: &str, now: &str, stt: &T) -> Result<String, String> {
        let chunks = self.chunk_bytes(session_id)?;
        match stt.transcribe(&chunks) {
            Ok(text) => {
                self.conn()
                    .execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, ?3)", params![session_id, text, now])
                    .map_err(|e| e.to_string())?;
                self.conn()
                    .execute("UPDATE sessions SET stopped_at = ?2, status = 'done' WHERE id = ?1", params![session_id, now])
                    .map_err(|e| e.to_string())?;
                Ok(text)
            }
            Err(TranscribeError(_)) => {
                self.conn()
                    .execute("UPDATE sessions SET stopped_at = ?2, status = 'failed' WHERE id = ?1", params![session_id, now])
                    .map_err(|e| e.to_string())?;
                Err("transcription failed; audio retained".into())
            }
        }
    }

    pub fn search(&self, phrase: &str) -> Result<Vec<(String, String)>, String> {
        let guard = self.conn();
        let mut stmt = guard
            .prepare("SELECT t.session_id, t.text FROM transcripts_fts f JOIN transcripts t ON t.id = f.rowid WHERE transcripts_fts MATCH ?1")
            .map_err(|e| e.to_string())?;
        stmt.query_map(params![phrase], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_transcript(&self, session_id: &str) -> Result<Option<String>, String> {
        self.conn()
            .query_row("SELECT text FROM transcripts WHERE session_id = ?1 ORDER BY id DESC LIMIT 1", params![session_id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn list_sessions(&self) -> Result<Vec<String>, String> {
        let guard = self.conn();
        let mut stmt = guard.prepare("SELECT id FROM sessions ORDER BY started_at DESC").map_err(|e| e.to_string())?;
        stmt.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Audio retention in days; 0 = keep forever. Default 90.
    pub fn retention_days(&self) -> i64 {
        self.conn()
            .query_row("SELECT value FROM settings WHERE key = 'retention_days'", [], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(90)
    }

    pub fn set_retention_days(&self, days: i64) -> Result<(), String> {
        if days < 0 {
            return Err("retention_days must be >= 0".into());
        }
        self.conn()
            .execute(
                "INSERT INTO settings (key, value) VALUES ('retention_days', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![days.to_string()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Delete audio files and chunk rows for sessions stopped more than the
    /// retention period ago. Transcripts and sessions are kept.
    pub fn purge_expired_audio(&self, now_iso: &str) -> Result<usize, String> {
        let days = self.retention_days();
        if days == 0 {
            return Ok(0);
        }
        let cutoff = date_minus_days(now_iso, days);
        let paths: Vec<String> = {
            let guard = self.conn();
            let mut stmt = guard
                .prepare("SELECT c.path FROM chunks c JOIN sessions s ON s.id = c.session_id WHERE s.stopped_at IS NOT NULL AND s.stopped_at < ?1")
                .map_err(|e| e.to_string())?;
            stmt.query_map(params![cutoff], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        for p in &paths {
            let _ = fs::remove_file(p);
        }
        let n = self
            .conn()
            .execute(
                "DELETE FROM chunks WHERE session_id IN (SELECT id FROM sessions WHERE stopped_at IS NOT NULL AND stopped_at < ?1)",
                params![cutoff],
            )
            .map_err(|e| e.to_string())?;
        Ok(n)
    }

    pub fn purge(&self, session_id: &str) -> Result<(), String> {
        let paths: Vec<String> = {
            let guard = self.conn();
            let mut stmt = guard.prepare("SELECT path FROM chunks WHERE session_id = ?1").map_err(|e| e.to_string())?;
            stmt.query_map(params![session_id], |r| r.get(0)).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?
        };
        for p in &paths {
            let _ = fs::remove_file(p);
        }
        self.conn().execute("DELETE FROM chunks WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        self.conn().execute("DELETE FROM transcripts WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        self.conn().execute("DELETE FROM sessions WHERE id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        Ok(())
    }
}

trait Optional<T> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error>;
}
impl<T> Optional<T> for Result<T, rusqlite::Error> {
    fn optional(self) -> Result<Option<T>, rusqlite::Error> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn now_iso() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}.000000000+00:00")
}

#[derive(Serialize)]
struct ApiError {
    error: String,
}
fn err(msg: &str) -> axum::response::Response {
    (StatusCode::BAD_REQUEST, axum::Json(ApiError { error: msg.into() })).into_response()
}

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
    pub stt: Arc<dyn Transcriber>,
}

#[derive(Deserialize)]
struct StartBody {
    id: String,
}

async fn start(State(s): State<AppState>, axum::Json(b): axum::Json<StartBody>) -> axum::response::Response {
    let now = now_iso();
    match s.store.start_session(&b.id, &now) {
        Ok(()) => (StatusCode::CREATED, axum::Json(serde_json::json!({"id": b.id, "status": "recording"}))).into_response(),
        Err(e) => err(&e),
    }
}

async fn consent(State(s): State<AppState>, Path(id): Path<String>) -> axum::response::Response {
    let now = now_iso();
    match s.store.mark_consent(&id, &now) {
        Ok(()) => (StatusCode::OK, axum::Json(serde_json::json!({"consent_shown_at": now}))).into_response(),
        Err(e) => err(&e),
    }
}

async fn chunk(State(s): State<AppState>, Path((id, seq)): Path<(String, i64)>, body: axum::body::Bytes) -> axum::response::Response {
    if !s.store.has_consent(&id) {
        return err("consent required before first chunk");
    }
    match s.store.add_chunk(&id, seq, &body, 0) {
        Ok(()) => (StatusCode::CREATED, axum::Json(serde_json::json!({"seq": seq}))).into_response(),
        Err(e) => err(&e),
    }
}

async fn stop(State(s): State<AppState>, Path(id): Path<String>) -> axum::response::Response {
    let now = now_iso();
    match s.store.stop_and_transcribe(&id, &now, s.stt.as_ref()) {
        Ok(text) => (StatusCode::OK, axum::Json(serde_json::json!({"transcript": text}))).into_response(),
        Err(e) => err(&e),
    }
}

async fn transcript(State(s): State<AppState>, Path(id): Path<String>) -> axum::response::Response {
    match s.store.get_transcript(&id) {
        Ok(Some(t)) => (StatusCode::OK, axum::Json(serde_json::json!({"transcript": t}))).into_response(),
        Ok(None) => err("no transcript"),
        Err(e) => err(&e),
    }
}

async fn search(
    State(s): State<AppState>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    match q.get("q") {
        Some(phrase) => match s.store.search(phrase) {
            Ok(hits) => (StatusCode::OK, axum::Json(hits)).into_response(),
            Err(e) => err(&e),
        },
        None => err("missing q"),
    }
}

async fn sessions(State(s): State<AppState>) -> axum::response::Response {
    match s.store.list_sessions() {
        Ok(ids) => (StatusCode::OK, axum::Json(ids)).into_response(),
        Err(e) => err(&e),
    }
}

async fn purge(State(s): State<AppState>, Path(id): Path<String>) -> axum::response::Response {
    match s.store.purge(&id) {
        Ok(()) => (StatusCode::OK, axum::Json(serde_json::json!({"purged": id}))).into_response(),
        Err(e) => err(&e),
    }
}

/// Subtract `days` from an ISO-8601 date/time, returning the date part.
/// Uses the civil-from-days algorithm (Howard Hinnant); no chrono needed.
fn date_minus_days(iso: &str, days: i64) -> String {
    let (y, m, d): (i64, i64, i64) = match iso.get(0..10).and_then(|s| {
        let mut it = s.split('-');
        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?))
    }) {
        Some(v) => v,
        None => return String::new(),
    };
    let z = days_from_civil(y, m, d) - days;
    let (yy, mm, dd) = civil_from_days(z);
    format!("{yy:04}-{mm:02}-{dd:02}")
}
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

async fn get_retention(State(s): State<AppState>) -> axum::response::Response {
    (StatusCode::OK, axum::Json(serde_json::json!({"retention_days": s.store.retention_days()}))).into_response()
}

async fn set_retention(State(s): State<AppState>, axum::Json(b): axum::Json<serde_json::Value>) -> axum::response::Response {
    let days = b.get("retention_days").and_then(|v| v.as_i64()).unwrap_or(-1);
    match s.store.set_retention_days(days) {
        Ok(()) => match s.store.purge_expired_audio(&now_iso()) {
            Ok(_) => (StatusCode::OK, axum::Json(serde_json::json!({"retention_days": days}))).into_response(),
            Err(e) => err(&e),
        },
        Err(e) => err(&e),
    }
}

async fn index() -> axum::response::Response {
    Html(include_str!("../assets/index.html")).into_response()
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/sessions", post(start).get(sessions))
        .route("/sessions/{id}/consent", post(consent))
        .route("/sessions/{id}/chunks/{seq}", post(chunk))
        .route("/sessions/{id}/stop", post(stop))
        .route("/sessions/{id}/transcript", get(transcript))
        .route("/sessions/{id}", delete(purge))
        .route("/settings/retention", get(get_retention).put(set_retention))
        .route("/search", get(search))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_stt::TestTranscriber;

    fn tmp_store() -> Store {
        let dir = std::env::temp_dir().join(format!(
            "capture-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        Store::open(&dir.join("db.sqlite"), &dir.join("audio")).unwrap()
    }

    #[test]
    fn fts5_search_finds_transcript() {
        let store = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z").unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        store.add_chunk("s1", 0, b"hello", 100).unwrap();
        store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap();
        // TestTranscriber emits "5" for a 5-byte chunk; search for it.
        assert_eq!(store.search("5").unwrap().len(), 1);
    }

    #[test]
    fn purge_removes_audio_and_rows() {
        let store = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z").unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        store.add_chunk("s1", 0, b"abc", 100).unwrap();
        store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap();
        store.purge("s1").unwrap();
        assert!(store.get_transcript("s1").unwrap().is_none());
        assert!(store.list_sessions().unwrap().is_empty());
    }

    #[test]
    fn retention_purges_audio_keeps_transcripts() {
        let store = tmp_store();
        assert_eq!(store.retention_days(), 90);
        store.set_retention_days(30).unwrap();
        store.start_session("old", "2026-11-01T00:00:00Z").unwrap();
        store.mark_consent("old", "2026-11-01T00:00:01Z").unwrap();
        store.add_chunk("old", 0, b"abc", 100).unwrap();
        store.stop_and_transcribe("old", "2026-11-01T00:01:00Z", &TestTranscriber).unwrap();
        store.start_session("new", "2026-12-20T00:00:00Z").unwrap();
        store.mark_consent("new", "2026-12-20T00:00:01Z").unwrap();
        store.add_chunk("new", 0, b"xyz", 100).unwrap();
        store.stop_and_transcribe("new", "2026-12-20T00:01:00Z", &TestTranscriber).unwrap();
        assert_eq!(store.purge_expired_audio("2026-12-22T00:00:00Z").unwrap(), 1);
        assert!(store.get_transcript("old").unwrap().is_some(), "transcript kept");
        assert_eq!(store.chunk_bytes("old").unwrap().len(), 0);
        assert_eq!(store.chunk_bytes("new").unwrap().len(), 1);
        store.set_retention_days(0).unwrap();
        assert_eq!(store.purge_expired_audio("2027-01-01T00:00:00Z").unwrap(), 0);
    }

    #[test]
    fn consent_required_before_chunk() {
        let store = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z").unwrap();
        assert!(!store.has_consent("s1"));
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        assert!(store.has_consent("s1"));
    }
}
