//! Staff-scoped Capture persistence and API.

use axum::{
    Extension, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
};
use linchpin_stt::{TranscribeError, Transcriber};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};

/// Axum's default request-body limit: the largest WAV an upload can commit.
const MAX_CHUNK_BYTES: u64 = 2 * 1024 * 1024;

const SCHEMA: &str = "
PRAGMA secure_delete = ON;
CREATE TABLE IF NOT EXISTS playback_segments (
    session_id TEXT NOT NULL, seq INTEGER NOT NULL, start_ms INTEGER NOT NULL,
    wav BLOB NOT NULL, PRIMARY KEY (session_id, seq)
);
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY, started_at TEXT NOT NULL, stopped_at TEXT,
    status TEXT NOT NULL, consent_shown_at TEXT
);
CREATE TABLE IF NOT EXISTS upload_completion (
    session_id TEXT PRIMARY KEY, chunk_count INTEGER
);
CREATE TABLE IF NOT EXISTS webm_uploads (
    session_id TEXT PRIMARY KEY, size_bytes INTEGER NOT NULL DEFAULT 0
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
struct Store {
    db: Arc<std::sync::Mutex<Connection>>,
    audio_dir: PathBuf,
}

impl Store {
    pub fn open(db_path: &FsPath, audio_dir: &FsPath) -> Result<Self, String> {
        fs::create_dir_all(audio_dir).map_err(|e| e.to_string())?;
        let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        Ok(Self { db: Arc::new(std::sync::Mutex::new(conn)), audio_dir: audio_dir.to_path_buf() })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }

    fn start_session(&self, id: &str, now: &str, require_complete_upload: bool, webm: bool) -> Result<(), String> {
        let mut conn = self.conn();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO sessions (id, started_at, status) VALUES (?1, ?2, 'recording')", params![id, now]).map_err(|e| e.to_string())?;
        if require_complete_upload || webm {
            tx.execute("INSERT INTO upload_completion (session_id) VALUES (?1)", [id]).map_err(|e| e.to_string())?;
        }
        if webm {
            tx.execute("INSERT INTO webm_uploads (session_id) VALUES (?1)", [id]).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    fn mark_consent(&self, id: &str, now: &str) -> Result<Option<String>, String> {
        self.conn().query_row(
            "UPDATE sessions SET consent_shown_at = COALESCE(consent_shown_at, ?2) WHERE id = ?1 AND status = 'recording' RETURNING consent_shown_at",
            params![id, now],
            |row| row.get(0),
        ).optional().map_err(|e| e.to_string())
    }

    fn add_chunk(&self, session_id: &str, seq: i64, bytes: &[u8], duration_ms: i64) -> Result<bool, String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        // WAV duration is validated as positive. Zero marks a WebM continuation.
        let webm = duration_ms == 0;
        let extension = if webm { "webm" } else { "wav" };
        let path = self.audio_dir.join(format!("{session_id}-{seq}.{extension}"));
        let inserted = tx
            .execute(
                "INSERT INTO chunks (session_id, seq, path, duration_ms)
             SELECT id, ?2, ?3, ?4 FROM sessions WHERE id = ?1 AND status = 'recording' AND consent_shown_at IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = ?1 AND seq = ?2)
             AND NOT EXISTS (SELECT 1 FROM upload_completion WHERE session_id = ?1 AND chunk_count IS NOT NULL)
             AND (EXISTS (SELECT 1 FROM webm_uploads WHERE session_id = ?1)) = (?4 = 0)",
                params![session_id, seq, path.to_string_lossy(), duration_ms],
            )
            .map_err(|e| e.to_string())?;
        if inserted == 0 {
            // A lost receipt can be retried without replacing previously committed audio.
            let previous: Option<String> = tx
                .query_row(
                    "SELECT c.path FROM chunks c JOIN upload_completion u ON u.session_id = c.session_id
                 JOIN sessions s ON s.id = c.session_id
                 WHERE c.session_id = ?1 AND c.seq = ?2 AND c.duration_ms = ?3 AND s.status = 'recording'",
                    params![session_id, seq, duration_ms],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            return match previous {
                Some(path) => fs::read(path).map(|stored| stored == bytes).map_err(|e| e.to_string()),
                None => Ok(false),
            };
        }
        if webm
            && tx
                .execute(
                    "UPDATE webm_uploads SET size_bytes = size_bytes + ?2
             WHERE session_id = ?1 AND size_bytes + ?2 <= ?3",
                    params![session_id, bytes.len() as i64, MAX_WEBM_BYTES as i64],
                )
                .map_err(|e| e.to_string())?
                == 0
        {
            return Ok(false);
        }
        linchpin_sealed_store::atomic_write(&self.audio_dir, &path, bytes).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(true)
    }

    fn complete_upload(&self, id: &str, chunk_count: i64) -> rusqlite::Result<bool> {
        // One SQLite statement serializes this check with uploads and Stop.
        self.conn()
            .query_row(
                "UPDATE upload_completion SET chunk_count = ?2 WHERE session_id = ?1
             AND (chunk_count = ?2 OR (
                 chunk_count IS NULL
                 AND EXISTS (SELECT 1 FROM sessions WHERE id = ?1 AND status = 'recording' AND consent_shown_at IS NOT NULL)
                 AND (SELECT COUNT(*) FROM chunks WHERE session_id = ?1) = ?2
                 AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = ?1 AND (seq < 0 OR seq >= ?2))
             )) RETURNING chunk_count",
                params![id, chunk_count],
                |_| Ok(true),
            )
            .optional()
            .map(|matched| matched.unwrap_or(false))
    }

    fn stop_and_transcribe(&self, id: &str, now: &str, stt: &dyn Transcriber) -> Result<String, String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        if tx
            .execute(
                "UPDATE sessions SET stopped_at = ?2, status = 'done' WHERE id = ?1 AND status = 'recording' AND consent_shown_at IS NOT NULL
                 AND NOT EXISTS (SELECT 1 FROM upload_completion WHERE session_id = ?1 AND chunk_count IS NULL)",
                params![id, now],
            )
            .map_err(|e| e.to_string())?
            == 0
        {
            let saved = tx
                .query_row(
                    "SELECT t.text FROM transcripts t JOIN upload_completion u ON u.session_id = t.session_id
                 JOIN sessions s ON s.id = t.session_id WHERE t.session_id = ?1 AND s.status = 'done'",
                    [id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            return saved.ok_or_else(|| "session requires consent and a complete upload before Stop".into());
        }
        let chunks = {
            let mut stmt = tx.prepare("SELECT path FROM chunks WHERE session_id = ?1 ORDER BY seq").map_err(|e| e.to_string())?;
            stmt.query_map(params![id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .map(|path| fs::read(path.map_err(|e| e.to_string())?).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?
        };
        let webm: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM webm_uploads WHERE session_id = ?1)", [id], |row| row.get(0)).map_err(|e| e.to_string())?;
        let decoded = if webm { decode_webm(chunks) } else { Ok(chunks) };
        let text = match &decoded {
            Ok(segments) if webm => {
                segments.iter().map(|wav| stt.transcribe(std::slice::from_ref(wav))).collect::<Result<Vec<_>, _>>().map(|parts| parts.join(" "))
            }
            Ok(chunks) => stt.transcribe(chunks),
            Err(e) => Err(TranscribeError(e.to_string())),
        };
        let result = match text {
            Ok(text) => {
                if webm && let Ok(segments) = decoded {
                    let mut start_ms = 0;
                    for (seq, wav) in segments.iter().enumerate() {
                        let duration = wav_duration_ms(wav).ok_or("invalid decoded WAV")?;
                        tx.execute(
                            "INSERT INTO playback_segments (session_id, seq, start_ms, wav) VALUES (?1, ?2, ?3, ?4)",
                            params![id, seq, start_ms, wav],
                        )
                        .map_err(|e| e.to_string())?;
                        start_ms += duration;
                    }
                }
                tx.execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, ?3)", params![id, text, now])
                    .map_err(|e| e.to_string())?;
                Ok(text)
            }
            Err(TranscribeError(_)) => {
                tx.execute("UPDATE sessions SET status = 'failed' WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
                Err("transcription failed; audio retained".into())
            }
        };
        tx.commit().map_err(|e| e.to_string())?;
        result
    }

    /// Committed segment bytes for one session/sequence, or `None` when the
    /// segment is absent, not yet committed, expired, purged, or not a
    /// canonical WAV in this store. Expiry is checked here, not only when
    /// sessions are listed, so an expired segment stays unreadable.
    pub fn read_chunk(&self, session_id: &str, seq: i64, now: &str) -> Result<Option<Vec<u8>>, String> {
        if seq < 0 {
            return Ok(None);
        }
        let found: Option<(Option<String>, String, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT (SELECT path FROM chunks WHERE session_id = s.id AND seq = ?2), s.status, s.stopped_at
                 FROM sessions s WHERE s.id = ?1",
                params![session_id, seq],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((path, status, stopped_at)) = found else { return Ok(None) };
        // Only a stopped session is committed for playback: audio retained
        // after a failed transcription is served, in-flight recording audio
        // is not. A stopped status without a valid stop time is corrupt
        // state, reported without ever exposing audio.
        if status == "recording" {
            return Ok(None);
        }
        if !matches!(status.as_str(), "done" | "failed") {
            return Err("corrupt session state".into());
        }
        let Some(stopped_at) = stopped_at.as_deref() else { return Err("corrupt session state".into()) };
        let Ok(stopped) = chrono::DateTime::parse_from_rfc3339(stopped_at) else { return Err("corrupt session state".into()) };
        let Ok(now) = chrono::DateTime::parse_from_rfc3339(now) else { return Err("invalid timestamp".into()) };
        let days = self.retention_days().map_err(|e| e.to_string())?;
        // Same threshold as purge_expired_audio (julianday(now) - julianday
        // (stopped_at) >= days), computed in seconds with checked arithmetic
        // so a huge stored setting cannot overflow or panic.
        if days > 0
            && let Some(threshold) = days.checked_mul(86_400)
            && now.timestamp().saturating_sub(stopped.timestamp()) >= threshold
        {
            return Ok(None);
        }
        let wav: Option<Vec<u8>> = self
            .conn()
            .query_row(
                "SELECT wav FROM playback_segments WHERE session_id = ?1 AND seq = ?2 AND length(wav) <= ?3",
                params![session_id, seq, MAX_CHUNK_BYTES],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if wav.is_some() {
            return Ok(wav.filter(|bytes| wav_duration_ms(bytes).is_some()));
        }
        let Some(path) = path else { return Ok(None) };
        // Only the canonical path this store itself would have written.
        let expected = self.audio_dir.join(format!("{session_id}-{seq}.wav"));
        if path != expected.to_string_lossy() {
            return Ok(None);
        }
        let Ok(mut file) = fs::File::open(&expected) else { return Ok(None) };
        let Ok(meta) = file.metadata() else { return Ok(None) };
        if !meta.file_type().is_file() {
            return Ok(None);
        }
        // Bound allocation before reading: at most one byte past the cap.
        use std::io::Read as _;
        let mut bytes = Vec::new();
        std::io::Read::take(&mut file, MAX_CHUNK_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_CHUNK_BYTES || wav_duration_ms(&bytes).is_none() {
            return Ok(None);
        }
        Ok(Some(bytes))
    }

    fn playback_segments(&self, id: &str) -> rusqlite::Result<Vec<(i64, i64)>> {
        let guard = self.conn();
        let mut stmt = guard.prepare(
            "SELECT seq, start_ms FROM playback_segments WHERE session_id = ?1
             UNION ALL
             SELECT c.seq, COALESCE(SUM(c.duration_ms) OVER (ORDER BY c.seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0)
             FROM chunks c JOIN sessions s ON s.id = c.session_id
             WHERE c.session_id = ?1 AND c.duration_ms > 0 AND s.status IN ('done', 'failed')
             ORDER BY seq",
        )?;
        stmt.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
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

    /// Each recording whose transcript contains the words of `phrase` together, newest first.
    fn find(&self, phrase: &str) -> rusqlite::Result<Vec<TranscriptHit>> {
        let guard = self.conn();
        // Quoted, so that FTS5 reads the text as words and never as query syntax.
        let quoted = format!("\"{}\"", phrase.replace('"', "\"\""));
        let mut stmt = guard.prepare(
            "SELECT s.id, s.started_at, snippet(transcripts_fts, 0, '', '', '…', 24)
             FROM transcripts_fts f JOIN transcripts t ON t.id = f.rowid JOIN sessions s ON s.id = t.session_id
             WHERE transcripts_fts MATCH ?1 ORDER BY s.started_at DESC, s.id, t.id DESC",
        )?;
        let mut hits = stmt
            .query_map([quoted], |row| Ok(TranscriptHit { session_id: row.get(0)?, started_at: row.get(1)?, excerpt: row.get(2)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        hits.dedup_by(|a, b| a.session_id == b.session_id);
        Ok(hits)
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

    fn retention_days(&self) -> rusqlite::Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'retention_days'", [], |row| row.get(0))
            .optional()?
            .unwrap_or(90))
    }

    fn set_retention_days(&self, days: i64) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES ('retention_days', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![days.to_string()],
        )?;
        Ok(())
    }

    fn purge_expired_audio(&self, now: &str) -> Result<(), String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let expired = {
            let mut stmt = tx
                .prepare(
                    "SELECT c.id, c.path FROM chunks c JOIN sessions s ON c.session_id = s.id
                 CROSS JOIN (SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'retention_days'), 90) AS days)
                 WHERE days > 0 AND julianday(?1) - julianday(s.stopped_at) >= days",
                )
                .map_err(|e| e.to_string())?;
            stmt.query_map([now], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        for (id, path) in expired {
            remove_audio(&path)?;
            tx.execute("DELETE FROM chunks WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        }
        tx.execute(
            "DELETE FROM playback_segments WHERE session_id IN (
                SELECT id FROM sessions
                CROSS JOIN (SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'retention_days'), 90) AS days)
                WHERE days > 0 AND julianday(?1) - julianday(stopped_at) >= days
            )",
            [now],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    fn purge(&self, session_id: &str) -> Result<(), String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let paths = {
            let mut stmt = tx.prepare("SELECT path FROM chunks WHERE session_id = ?1").map_err(|e| e.to_string())?;
            stmt.query_map(params![session_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        for path in paths {
            remove_audio(&path)?;
        }
        tx.execute("DELETE FROM playback_segments WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM chunks WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM transcripts WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM webm_uploads WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM upload_completion WHERE session_id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", params![session_id]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
}

const MAX_WEBM_BYTES: usize = 64 * 1024 * 1024;

fn decode_webm(chunks: Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>, TranscribeError> {
    #[cfg(feature = "capture-webm-trial")]
    {
        use linchpin_stt::webm::{DecodeLimits, decode_webm_opus};
        let total: usize = chunks.iter().map(Vec::len).sum();
        if total > MAX_WEBM_BYTES {
            return Err(TranscribeError("WebM input exceeds limit".into()));
        }
        let mut webm = Vec::with_capacity(total);
        for chunk in chunks {
            webm.extend(chunk);
        }
        let decoded = decode_webm_opus(&webm, &DecodeLimits::default()).map_err(|e| TranscribeError(e.to_string()))?;
        Ok(decoded.segments.into_iter().map(|segment| segment.wav).collect())
    }
    #[cfg(not(feature = "capture-webm-trial"))]
    {
        let _ = chunks;
        Err(TranscribeError("WebM trial is disabled".into()))
    }
}

fn remove_audio(path: &str) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Serialize)]
struct ApiError {
    error: String,
}
fn err(msg: &str) -> axum::response::Response {
    (StatusCode::BAD_REQUEST, axum::Json(ApiError { error: msg.into() })).into_response()
}

#[derive(Clone)]
pub(crate) struct CaptureSession {
    store: Store,
    stt: Arc<dyn Transcriber>,
}

#[derive(Deserialize)]
struct StartQuery {
    #[serde(default)]
    require_complete_upload: bool,
    #[serde(default)]
    webm: bool,
}

async fn start(Extension(s): Extension<CaptureSession>, Query(query): Query<StartQuery>) -> axum::response::Response {
    if query.webm && !cfg!(feature = "capture-webm-trial") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
    let mut raw = [0_u8; 16];
    if getrandom::fill(&mut raw).is_err() {
        return storage_error();
    }
    let id = format!("{:032x}", u128::from_be_bytes(raw));
    on_storage_thread(move || match s.store.start_session(&id, &now, query.require_complete_upload, query.webm) {
        Ok(()) => (StatusCode::CREATED, axum::Json(serde_json::json!({"id": id, "status": "recording"}))).into_response(),
        Err(_) => storage_error(),
    })
    .await
}

async fn consent(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
    on_storage_thread(move || match s.store.mark_consent(&id, &now) {
        Ok(Some(at)) => (StatusCode::OK, axum::Json(serde_json::json!({"consent_shown_at": at}))).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => storage_error(),
    })
    .await
}

#[derive(Deserialize)]
struct ChunkQuery {
    seq: i64,
    duration_ms: i64,
}

async fn chunk(
    Extension(s): Extension<CaptureSession>,
    Path(id): Path<String>,
    Query(chunk): Query<ChunkQuery>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let mime = headers.get(axum::http::header::CONTENT_TYPE).and_then(|value| value.to_str().ok());
    let duration_ms = match mime {
        Some("audio/wav") => {
            let Some(ms) = wav_duration_ms(&body) else {
                return err("expected mono 16 kHz PCM16 WAV");
            };
            ms
        }
        Some("audio/webm" | "audio/webm;codecs=opus") if cfg!(feature = "capture-webm-trial") => {
            if body.is_empty() || chunk.seq >= 1_200 {
                return err("invalid WebM chunk");
            }
            0
        }
        _ => return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
    };
    if chunk.seq < 0 || chunk.duration_ms != duration_ms {
        return err("invalid chunk metadata");
    }
    on_storage_thread(move || match s.store.add_chunk(&id, chunk.seq, &body, duration_ms) {
        Ok(true) => (StatusCode::CREATED, axum::Json(serde_json::json!({"seq": chunk.seq}))).into_response(),
        Ok(false) => (StatusCode::CONFLICT, "chunk requires a recording with consent and an unused sequence").into_response(),
        Err(_) => storage_error(),
    })
    .await
}

// shortcut: accepts canonical PCM WAV until the browser container decoder lands.
fn wav_duration_ms(bytes: &[u8]) -> Option<i64> {
    let header = bytes.get(..44)?;
    let data_len = bytes.len() - header.len();
    let riff_size = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
    let wav_size = u32::from_le_bytes(header[40..44].try_into().ok()?) as usize;
    // PCM, one channel, 16 kHz, 32000 bytes/s, block alignment 2, 16 bits.
    const FORMAT: &[u8] = b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data";
    if &header[..4] != b"RIFF" || &header[8..40] != FORMAT || riff_size != bytes.len() - 8 || wav_size != data_len || !data_len.is_multiple_of(2) {
        return None;
    }
    let ms = i64::try_from(data_len / 32).ok()?;
    (ms > 0).then_some(ms)
}

#[derive(Deserialize)]
struct CompleteUploadQuery {
    chunk_count: i64,
}

async fn complete_upload(
    Extension(s): Extension<CaptureSession>,
    Path(id): Path<String>,
    Query(query): Query<CompleteUploadQuery>,
) -> axum::response::Response {
    if query.chunk_count <= 0 {
        return err("chunk count must be positive");
    }
    on_storage_thread(move || match s.store.complete_upload(&id, query.chunk_count) {
        Ok(true) => axum::Json(serde_json::json!({"chunk_count": query.chunk_count})).into_response(),
        Ok(false) => (StatusCode::CONFLICT, "upload completion requires every chunk in the recording").into_response(),
        Err(_) => storage_error(),
    })
    .await
}

async fn stop(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
    match tokio::task::spawn_blocking(move || s.store.stop_and_transcribe(&id, &now, s.stt.as_ref())).await {
        Ok(Ok(text)) => (StatusCode::OK, axum::Json(serde_json::json!({"transcript": text}))).into_response(),
        Ok(Err(e)) if e == "transcription failed; audio retained" => (StatusCode::UNPROCESSABLE_ENTITY, e).into_response(),
        Ok(Err(e)) if e == "session requires consent and a complete upload before Stop" => (StatusCode::CONFLICT, e).into_response(),
        _ => storage_error(),
    }
}

enum RangeOutcome {
    Full,
    Range(u64, u64),
    Unsatisfiable,
}

/// Parse a single `bytes` Range. Other units are ignored (full response);
/// a present but malformed or out-of-bounds range is unsatisfiable.
fn parse_range(value: &str, len: u64) -> RangeOutcome {
    let Some(spec) = value.strip_prefix("bytes=") else { return RangeOutcome::Full };
    if spec.contains(',') {
        return RangeOutcome::Unsatisfiable;
    }
    let spec = spec.trim();
    if let Some(suffix) = spec.strip_prefix('-') {
        return match suffix.parse::<u64>() {
            Ok(n) if n > 0 && len > 0 => RangeOutcome::Range(len.saturating_sub(n), len - 1),
            _ => RangeOutcome::Unsatisfiable,
        };
    }
    let Some((start, end)) = spec.split_once('-') else { return RangeOutcome::Unsatisfiable };
    let Ok(start) = start.trim().parse::<u64>() else { return RangeOutcome::Unsatisfiable };
    if start >= len {
        return RangeOutcome::Unsatisfiable;
    }
    let end = if end.trim().is_empty() {
        len - 1
    } else {
        match end.trim().parse::<u64>() {
            Ok(end) if end >= start => end.min(len - 1),
            _ => return RangeOutcome::Unsatisfiable,
        }
    };
    RangeOutcome::Range(start, end)
}

async fn get_chunk(
    Extension(s): Extension<CaptureSession>,
    Path((id, seq)): Path<(String, i64)>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    chunk_audio(s, id, seq, headers, false).await
}

async fn head_chunk(
    Extension(s): Extension<CaptureSession>,
    Path((id, seq)): Path<(String, i64)>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    chunk_audio(s, id, seq, headers, true).await
}

async fn chunk_audio(s: CaptureSession, id: String, seq: i64, headers: axum::http::HeaderMap, head: bool) -> axum::response::Response {
    let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
    let range_header = headers.get(axum::http::header::RANGE).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let found = tokio::task::spawn_blocking(move || s.store.read_chunk(&id, seq, &now)).await;
    let Ok(Ok(Some(bytes))) = found else {
        return if matches!(found, Ok(Ok(None))) { StatusCode::NOT_FOUND.into_response() } else { storage_error() };
    };
    let len = bytes.len() as u64;
    let response = axum::response::Response::builder().header(axum::http::header::CONTENT_TYPE, "audio/wav").header("Accept-Ranges", "bytes");
    let (status, slice, content_range) = match range_header.as_deref().map(|value| parse_range(value, len)) {
        Some(RangeOutcome::Range(start, end)) => {
            (StatusCode::PARTIAL_CONTENT, &bytes[start as usize..=end as usize], Some(format!("bytes {start}-{end}/{len}")))
        }
        Some(RangeOutcome::Unsatisfiable) => {
            return axum::response::Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(axum::http::header::CONTENT_TYPE, "audio/wav")
                .header("Accept-Ranges", "bytes")
                .header("Content-Range", format!("bytes */{len}"))
                .header(axum::http::header::CONTENT_LENGTH, 0)
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| storage_error());
        }
        _ => (StatusCode::OK, &bytes[..], None),
    };
    let mut response = response.status(status).header(axum::http::header::CONTENT_LENGTH, slice.len());
    if let Some(range) = content_range {
        response = response.header("Content-Range", range);
    }
    response.body(if head { axum::body::Body::empty() } else { axum::body::Body::from(slice.to_vec()) }).unwrap_or_else(|_| storage_error())
}

async fn transcript(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || match s.store.get_transcript(&id) {
        Ok(Some(t)) => (StatusCode::OK, axum::Json(serde_json::json!({"transcript": t}))).into_response(),
        Ok(None) => err("no transcript"),
        Err(_) => storage_error(),
    })
    .await
}

async fn playback(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || {
        let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
        if s.store.purge_expired_audio(&now).is_err() {
            return storage_error();
        }
        match s.store.playback_segments(&id) {
            Ok(segments) => axum::Json(segments).into_response(),
            Err(_) => storage_error(),
        }
    })
    .await
}

async fn search(
    Extension(s): Extension<CaptureSession>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    on_storage_thread(move || match q.get("q") {
        Some(phrase) => match s.store.search(phrase) {
            Ok(hits) => (StatusCode::OK, axum::Json(hits)).into_response(),
            Err(_) => storage_error(),
        },
        None => err("missing q"),
    })
    .await
}

async fn sessions(Extension(s): Extension<CaptureSession>) -> axum::response::Response {
    on_storage_thread(move || {
        let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
        match s.store.purge_expired_audio(&now).and_then(|()| s.store.list_sessions()) {
            Ok(ids) => axum::Json(ids).into_response(),
            Err(_) => storage_error(),
        }
    })
    .await
}

async fn purge(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || match s.store.purge(&id) {
        Ok(()) => (StatusCode::OK, axum::Json(serde_json::json!({"purged": id}))).into_response(),
        Err(_) => storage_error(),
    })
    .await
}

#[derive(Deserialize)]
struct Retention {
    retention_days: i64,
}

async fn get_retention(Extension(s): Extension<CaptureSession>) -> axum::response::Response {
    on_storage_thread(move || match s.store.retention_days() {
        Ok(days) => axum::Json(serde_json::json!({"retention_days": days})).into_response(),
        Err(_) => storage_error(),
    })
    .await
}

async fn set_retention(Extension(s): Extension<CaptureSession>, axum::Json(setting): axum::Json<Retention>) -> axum::response::Response {
    let days = setting.retention_days;
    if days < 0 {
        return err("retention_days must be nonnegative");
    }
    on_storage_thread(move || {
        if s.set_retention_days(days).is_err() {
            return storage_error();
        }
        axum::Json(serde_json::json!({"retention_days": days})).into_response()
    })
    .await
}

/// One recording that a search found.
pub(crate) struct TranscriptHit {
    pub(crate) session_id: String,
    pub(crate) started_at: String,
    pub(crate) excerpt: String,
}

impl CaptureSession {
    /// This person's recordings whose transcript contains `phrase`.
    pub(crate) fn find(&self, phrase: &str) -> Result<Vec<TranscriptHit>, String> {
        self.store.find(phrase).map_err(|e| e.to_string())
    }

    /// How long this person's audio is kept, in days. Zero keeps it until they delete it.
    pub(crate) fn retention_days(&self) -> Result<i64, String> {
        self.store.retention_days().map_err(|e| e.to_string())
    }

    /// Saves the choice, then deletes audio that is already older than it.
    pub(crate) fn set_retention_days(&self, days: i64) -> Result<(), String> {
        let now = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339();
        self.store.set_retention_days(days).map_err(|e| e.to_string())?;
        self.store.purge_expired_audio(&now)
    }
}

pub(crate) fn api<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/sessions", post(start).get(sessions))
        .route("/sessions/{id}/consent", post(consent))
        .route("/sessions/{id}/chunks", post(chunk))
        .route("/sessions/{id}/chunks/{seq}", get(get_chunk).head(head_chunk))
        .route("/sessions/{id}/uploads/complete", post(complete_upload))
        .route("/sessions/{id}/stop", post(stop))
        .route("/sessions/{id}/audio", get(playback))
        .route("/sessions/{id}/transcript", get(transcript))
        .route("/sessions/{id}", delete(purge))
        .route("/settings/retention", get(get_retention).put(set_retention))
        .route("/search", get(search))
}

async fn on_storage_thread(work: impl FnOnce() -> axum::response::Response + Send + 'static) -> axum::response::Response {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| storage_error())
}

fn storage_error() -> axum::response::Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Capture storage unavailable").into_response()
}

#[derive(Clone)]
pub struct Capture {
    data_dir: PathBuf,
    stt: Arc<dyn Transcriber>,
}

impl Capture {
    pub fn open(config: crate::config::CaptureConfig) -> Result<Self, String> {
        for file in ["config.json", "tokenizer.json", "model.safetensors"] {
            if !config.model_dir.join(file).is_file() {
                return Err(format!("capture.model_dir is missing {file}"));
            }
        }
        let data_dir = config.data_dir.join("staff");
        linchpin_sealed_store::ensure_private_dir(&config.data_dir).map_err(|e| e.to_string())?;
        linchpin_sealed_store::ensure_private_dir(&data_dir).map_err(|e| e.to_string())?;
        Ok(Self { data_dir, stt: Arc::new(linchpin_stt::candle_whisper::CandleTranscriber::new(config.model_dir)) })
    }

    pub(crate) fn session(&self, user_id: &str) -> Result<CaptureSession, String> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        let dir = self.data_dir.join(URL_SAFE_NO_PAD.encode(Sha256::digest(user_id.as_bytes())));
        let store = Store::open(&dir.join("capture.sqlite"), &dir.join("audio"))?;
        Ok(CaptureSession { store, stt: self.stt.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_stt::TestTranscriber;

    fn tmp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("db.sqlite"), &dir.path().join("audio")).unwrap();
        (dir, store)
    }

    #[test]
    fn stop_requires_a_complete_upload_and_replays_success() {
        let (dir, store) = tmp_store();
        let peer = Store::open(&dir.path().join("db.sqlite"), &dir.path().join("audio")).unwrap();
        let now = "2026-12-21T00:00:00Z";
        store.start_session("s1", now, true, false).unwrap();
        store.mark_consent("s1", now).unwrap();
        assert!(store.add_chunk("s1", 0, b"hello", 100).unwrap());
        assert!(!peer.complete_upload("s1", 3).unwrap());
        // A count match alone would accept a gap followed by a later sequence.
        assert!(store.add_chunk("s1", 2, b"end", 100).unwrap());
        assert!(!peer.complete_upload("s1", 2).unwrap());
        assert!(peer.stop_and_transcribe("s1", now, &TestTranscriber).is_err());
        assert!(peer.get_transcript("s1").unwrap().is_none());
        assert!(peer.search("hello").unwrap().is_empty());

        assert!(store.add_chunk("s1", 1, b"middle", 100).unwrap());
        assert!(peer.stop_and_transcribe("s1", now, &TestTranscriber).is_err());
        assert!(peer.complete_upload("s1", 3).unwrap());
        assert!(store.complete_upload("s1", 3).unwrap());
        assert!(!store.complete_upload("s1", 2).unwrap());
        assert!(store.add_chunk("s1", 2, b"end", 100).unwrap());
        assert!(!store.add_chunk("s1", 2, b"BAD", 100).unwrap());
        assert!(!store.add_chunk("s1", 3, b"late", 100).unwrap());

        assert_eq!(peer.stop_and_transcribe("s1", now, &TestTranscriber).unwrap(), "5 6 3");
        assert_eq!(store.stop_and_transcribe("s1", now, &TestTranscriber).unwrap(), "5 6 3");
        assert_eq!(store.search("6").unwrap().len(), 1);
        store.purge("s1").unwrap();
        assert!(!peer.complete_upload("s1", 3).unwrap());
    }

    #[test]
    fn wav_upload_requires_complete_canonical_pcm() {
        let mut wav = b"RIFF\x44\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data\x20\0\0\0".to_vec();
        wav.extend([0; 32]);
        assert_eq!(wav_duration_ms(&wav), Some(1));
        wav.pop();
        assert_eq!(wav_duration_ms(&wav), None);
    }

    #[test]
    fn find_reads_the_text_as_words_and_names_each_recording_once() {
        let (_dir, store) = tmp_store();
        for (id, at, text) in [
            ("old", "2026-12-01T09:00:00Z", "The lease ends in \"March\" next year."),
            ("new", "2026-12-20T09:00:00Z", "We agreed the lease ends soon."),
        ] {
            store.start_session(id, at, true, false).unwrap();
            for _ in 0..2 {
                store.conn().execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, ?3)", params![id, text, at]).unwrap();
            }
        }
        let found = |phrase: &str| store.find(phrase).unwrap().into_iter().map(|hit| hit.session_id).collect::<Vec<_>>();
        assert_eq!(found("LEASE ends"), ["new", "old"], "newest first, once each");
        assert_eq!(found("in \"march"), ["old"]);
        for syntax in ["\"", "lease OR", "NEAR(", "text:lease", "agreed NOT lease", "*", ""] {
            assert!(found(syntax).is_empty(), "{syntax} is text, not a query");
        }
        assert!(store.find("agreed").unwrap()[0].excerpt.contains("We agreed"));
    }

    #[test]
    fn fts5_search_finds_transcript() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        store.add_chunk("s1", 0, b"hello", 100).unwrap();
        store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap();
        // TestTranscriber emits "5" for a 5-byte chunk; search for it.
        assert_eq!(store.search("5").unwrap().len(), 1);
    }

    #[test]
    fn restart_preserves_recording_and_purge_removes_audio_and_rows() {
        let (dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        assert!(store.add_chunk("s1", 0, b"abc", 100).unwrap());
        drop(store);

        let audio = dir.path().join("audio");
        let store = Store::open(&dir.path().join("db.sqlite"), &audio).unwrap();
        assert_eq!(store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap(), "3");
        store.purge("s1").unwrap();
        assert!(audio.read_dir().unwrap().next().is_none());
        assert!(store.search("3").unwrap().is_empty());
        assert!(store.get_transcript("s1").unwrap().is_none());
        assert!(store.list_sessions().unwrap().is_empty());
    }

    #[test]
    fn retention_preserves_transcripts_and_only_removes_expired_audio() {
        let (dir, store) = tmp_store();
        assert_eq!(store.retention_days().unwrap(), 90);
        for (id, date) in [("old", "2026-11-01T00:00:00Z"), ("new", "2026-12-20T00:00:00Z")] {
            store.start_session(id, date, false, false).unwrap();
            store.mark_consent(id, date).unwrap();
            assert!(store.add_chunk(id, 0, b"abc", 100).unwrap());
            store.stop_and_transcribe(id, date, &TestTranscriber).unwrap();
        }
        store.set_retention_days(30).unwrap();
        store.purge_expired_audio("2026-12-22T00:00:00Z").unwrap();
        assert!(!dir.path().join("audio/old-0.wav").exists());
        assert!(dir.path().join("audio/new-0.wav").exists());
        assert!(store.get_transcript("old").unwrap().is_some());
        store.set_retention_days(0).unwrap();
        store.purge_expired_audio("2027-12-22T00:00:00Z").unwrap();
        assert!(dir.path().join("audio/new-0.wav").exists());
    }

    #[test]
    fn range_parsing_bounds_seeks() {
        assert!(matches!(parse_range("bytes=0-9", 100), RangeOutcome::Range(0, 9)));
        assert!(matches!(parse_range("bytes=90-", 100), RangeOutcome::Range(90, 99)));
        assert!(matches!(parse_range("bytes=-10", 100), RangeOutcome::Range(90, 99)));
        assert!(matches!(parse_range("bytes=-200", 100), RangeOutcome::Range(0, 99)));
        assert!(matches!(parse_range("bytes=0-200", 100), RangeOutcome::Range(0, 99)));
        assert!(matches!(parse_range("bytes=100-", 100), RangeOutcome::Unsatisfiable));
        assert!(matches!(parse_range("bytes=9-5", 100), RangeOutcome::Unsatisfiable));
        assert!(matches!(parse_range("bytes=-0", 100), RangeOutcome::Unsatisfiable));
        assert!(matches!(parse_range("bytes=0-1,5-6", 100), RangeOutcome::Unsatisfiable));
        assert!(matches!(parse_range("items=0-9", 100), RangeOutcome::Full));
        assert!(matches!(parse_range("bytes=abc", 100), RangeOutcome::Unsatisfiable));
    }

    fn synthetic_wav(data: &[u8]) -> Vec<u8> {
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(data);
        wav
    }

    #[test]
    fn stored_audio_readable_until_retention_expiry_without_listing() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        let wav = synthetic_wav(&[7; 64]);
        assert!(store.add_chunk("s1", 0, &wav, 2).unwrap());
        // In-flight recording audio is not committed for playback.
        assert!(store.read_chunk("s1", 0, "2026-12-21T00:00:02Z").unwrap().is_none());
        assert!(store.read_chunk("s1", 1, "2026-12-21T00:00:02Z").unwrap().is_none());
        assert!(store.read_chunk("missing", 0, "2026-12-21T00:00:02Z").unwrap().is_none());
        store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap();
        assert_eq!(store.read_chunk("s1", 0, "2026-12-21T00:01:01Z").unwrap().as_deref(), Some(wav.as_slice()));
        store.set_retention_days(1).unwrap();
        // Past retention, but no listing/purge has run: read is still refused.
        assert!(store.read_chunk("s1", 0, "2026-12-23T00:01:00Z").unwrap().is_none());
        assert_eq!(store.search("108").unwrap().len(), 1, "transcript stays searchable");
    }

    #[test]
    fn huge_retention_setting_does_not_expire_or_panic() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        let wav = synthetic_wav(&[7; 64]);
        assert!(store.add_chunk("s1", 0, &wav, 2).unwrap());
        store.stop_and_transcribe("s1", "2026-12-21T00:01:00Z", &TestTranscriber).unwrap();
        store.set_retention_days(i64::MAX).unwrap();
        assert_eq!(store.read_chunk("s1", 0, "9999-12-31T00:00:00Z").unwrap().as_deref(), Some(wav.as_slice()));
    }

    #[test]
    fn consent_required_before_chunk() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        assert!(!store.add_chunk("s1", 0, b"abc", 100).unwrap());
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        assert!(store.add_chunk("s1", 0, b"abc", 100).unwrap());
        assert!(!store.add_chunk("s1", 0, b"duplicate", 100).unwrap());
    }
}
