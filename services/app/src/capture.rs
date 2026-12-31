//! Staff-scoped Capture persistence and API.

use axum::{
    Extension, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
};
use linchpin_sealed_store::{Cipher, StoreError};
use linchpin_stt::{TranscribeError, Transcriber};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path as FsPath, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Axum's default request-body limit: the largest part that an upload can commit.
const MAX_CHUNK_BYTES: usize = 2 * 1024 * 1024;
/// The browser sends one part each minute, so this is more than the four hours it records.
const MAX_WEBM_PARTS: i64 = 600;
const MAX_WEBM_PART_SECONDS: usize = 180;
const MAX_RECORDING_BYTES: i64 = 256 * 1024 * 1024;
/// Audio of one person. A recording is refused at this size, but one in progress can finish.
const MAX_PERSON_BYTES: i64 = 5 * 1024 * 1024 * 1024;
/// A recording that receives no audio for this long has lost its browser.
const ABANDONED_AFTER_DAYS: f64 = 0.5;
const MISSING_PART: &str = "[Part of this recording could not be transcribed.]";
/// How long an unavailable Capture waits before it checks the folder and the model again.
const RECHECK: Duration = Duration::from_secs(60);
/// The app dies this many times on the same work, and then stops trying it.
const MAX_CRASHES: i64 = 3;

/// Whether a part is WebM, and its original bytes. The bytes are cleared when dropped.
type AudioPart = (bool, zeroize::Zeroizing<Vec<u8>>);

/// Times, states and sizes are plain so that SQLite can select on them. Words and audio are sealed.
const SCHEMA: &str = "
PRAGMA secure_delete = ON;
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY, started_at TEXT NOT NULL, updated_at TEXT NOT NULL, stopped_at TEXT,
    status TEXT NOT NULL, consent_shown_at TEXT, webm INTEGER NOT NULL,
    needs_count INTEGER NOT NULL, chunk_count INTEGER,
    size_bytes INTEGER NOT NULL DEFAULT 0, interrupted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS chunks (
    session_id TEXT NOT NULL, seq INTEGER NOT NULL, duration_ms INTEGER NOT NULL,
    text BLOB, failed INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (session_id, seq)
);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS attempts (session_id TEXT NOT NULL, seq INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY (session_id, seq));
CREATE TABLE IF NOT EXISTS transcripts (session_id TEXT PRIMARY KEY, text BLOB NOT NULL, created_at TEXT NOT NULL);
";

#[derive(Clone)]
struct Store {
    db: Arc<std::sync::Mutex<Connection>>,
    audio_dir: PathBuf,
    /// `None` when `capture.key` is unavailable. Recordings can then be listed and deleted.
    cipher: Option<Arc<Cipher>>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn now() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339()
}

impl Store {
    fn open(db_path: &FsPath, audio_dir: &FsPath, cipher: Option<Arc<Cipher>>) -> Result<Self, String> {
        fs::create_dir_all(audio_dir).map_err(text)?;
        let conn = Connection::open(db_path).map_err(text)?;
        // The transcription thread and requests share this file, and a slow disk holds a write for seconds.
        conn.busy_timeout(Duration::from_secs(30)).map_err(text)?;
        conn.execute_batch(SCHEMA).map_err(text)?;
        Ok(Self { db: Arc::new(std::sync::Mutex::new(conn)), audio_dir: audio_dir.to_path_buf(), cipher })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        lock(&self.db)
    }

    fn cipher(&self) -> Result<&Cipher, String> {
        self.cipher.as_deref().ok_or_else(|| "capture.key is unavailable".to_owned())
    }

    fn audio_path(&self, session_id: &str, seq: i64) -> PathBuf {
        self.audio_dir.join(format!("{session_id}-{seq}.bin"))
    }

    fn seal(&self, plain: &[u8], record: &str) -> Result<Vec<u8>, String> {
        self.cipher()?.seal(plain, record.as_bytes()).map_err(text)
    }

    fn unseal(&self, sealed: &[u8], record: &str) -> Result<String, String> {
        String::from_utf8(self.cipher()?.open(sealed, record.as_bytes()).map_err(text)?.to_vec()).map_err(text)
    }

    /// The stored bytes of one part. `None` when the file is gone.
    fn audio(&self, session_id: &str, seq: i64) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, String> {
        // The sealed record adds a version, a nonce and a tag to the part.
        match linchpin_sealed_store::read_capped(&self.audio_path(session_id, seq), MAX_CHUNK_BYTES + 64) {
            Ok(sealed) => self.cipher()?.open(&sealed, format!("audio/{session_id}/{seq}").as_bytes()).map(Some).map_err(text),
            Err(StoreError::NotFound) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `false` when this person's storage is full. A recording in progress counts as its largest
    /// size, and one without parts has no audio left.
    fn start_session(&self, id: &str, now: &str, require_complete_upload: bool, webm: bool) -> Result<bool, String> {
        self.conn()
            .execute(
                "INSERT INTO sessions (id, started_at, updated_at, status, webm, needs_count)
                 SELECT ?1, ?2, ?2, 'recording', ?3, ?4 WHERE ?6 > (
                     SELECT COALESCE(SUM(CASE WHEN status = 'recording' THEN ?5 ELSE size_bytes END), 0) FROM sessions
                     WHERE status = 'recording' OR EXISTS (SELECT 1 FROM chunks WHERE session_id = sessions.id))",
                params![id, now, webm, require_complete_upload || webm, MAX_RECORDING_BYTES, MAX_PERSON_BYTES],
            )
            .map(|inserted| inserted == 1)
            .map_err(text)
    }

    fn mark_consent(&self, id: &str, now: &str) -> Result<Option<String>, String> {
        self.conn().query_row(
            "UPDATE sessions SET consent_shown_at = COALESCE(consent_shown_at, ?2) WHERE id = ?1 AND status = 'recording' RETURNING consent_shown_at",
            params![id, now],
            |row| row.get(0),
        ).optional().map_err(text)
    }

    /// Commits one part. A WebM part has no duration until it is decoded, so it is sent as zero.
    fn add_chunk(&self, session_id: &str, seq: i64, bytes: &[u8], duration_ms: i64, now: &str) -> Result<bool, String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(text)?;
        let inserted = tx
            .execute(
                "INSERT INTO chunks (session_id, seq, duration_ms)
                 SELECT id, ?2, ?3 FROM sessions WHERE id = ?1 AND status = 'recording' AND consent_shown_at IS NOT NULL
                 AND chunk_count IS NULL AND webm = (?3 = 0) AND size_bytes + ?4 <= ?5
                 AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = ?1 AND seq = ?2)",
                params![session_id, seq, duration_ms, bytes.len() as i64, MAX_RECORDING_BYTES],
            )
            .map_err(text)?;
        if inserted == 0 {
            // A lost receipt can be retried without replacing previously committed audio. Its
            // duration may be known by now, because a part is transcribed when it arrives.
            let committed = tx
                .query_row(
                    "SELECT 1 FROM chunks c JOIN sessions s ON s.id = c.session_id
                     WHERE s.id = ?1 AND c.seq = ?2 AND s.needs_count AND s.status = 'recording' AND (s.webm OR c.duration_ms = ?3)",
                    params![session_id, seq, duration_ms],
                    |_| Ok(()),
                )
                .optional()
                .map_err(text)?;
            return match committed {
                Some(()) => Ok(self.audio(session_id, seq)?.is_some_and(|stored| *stored == bytes)),
                None => Ok(false),
            };
        }
        tx.execute("UPDATE sessions SET size_bytes = size_bytes + ?2, updated_at = ?3 WHERE id = ?1", params![session_id, bytes.len() as i64, now])
            .map_err(text)?;
        let sealed = self.cipher()?.seal(bytes, format!("audio/{session_id}/{seq}").as_bytes()).map_err(text)?;
        linchpin_sealed_store::atomic_write(&self.audio_dir, &self.audio_path(session_id, seq), &sealed).map_err(text)?;
        tx.commit().map_err(text)?;
        Ok(true)
    }

    fn complete_upload(&self, id: &str, chunk_count: i64) -> rusqlite::Result<bool> {
        // One SQLite statement serializes this check with uploads and Stop.
        self.conn()
            .query_row(
                "UPDATE sessions SET chunk_count = ?2 WHERE id = ?1 AND needs_count
                 AND (chunk_count = ?2 OR (
                     chunk_count IS NULL AND status = 'recording' AND consent_shown_at IS NOT NULL
                     AND (SELECT COUNT(*) FROM chunks WHERE session_id = ?1) = ?2
                     AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = ?1 AND (seq < 0 OR seq >= ?2))
                 )) RETURNING chunk_count",
                params![id, chunk_count],
                |_| Ok(true),
            )
            .optional()
            .map(|matched| matched.unwrap_or(false))
    }

    /// Ends a recording. The words follow when each part is transcribed. A repeated Stop succeeds.
    fn stop(&self, id: &str, now: &str) -> Result<bool, String> {
        let conn = self.conn();
        let stopped = conn
            .execute(
                "UPDATE sessions SET stopped_at = ?2, status = 'transcribing' WHERE id = ?1 AND status = 'recording'
                 AND consent_shown_at IS NOT NULL AND (chunk_count IS NOT NULL OR NOT needs_count)
                 AND EXISTS (SELECT 1 FROM chunks WHERE session_id = ?1)",
                params![id, now],
            )
            .map_err(text)?;
        if stopped > 0 {
            return Ok(true);
        }
        conn.query_row("SELECT status <> 'recording' FROM sessions WHERE id = ?1", [id], |row| row.get(0))
            .optional()
            .map(|stopped| stopped.unwrap_or(false))
            .map_err(text)
    }

    /// Saves what arrived from a recording whose browser closed or lost its connection for good.
    /// With `id`, does so now for that recording.
    fn finish_interrupted(&self, id: Option<&str>, now: &str) -> Result<bool, String> {
        let conn = self.conn();
        let saved = conn
            .execute(
                "UPDATE sessions SET stopped_at = updated_at, status = 'transcribing', interrupted = 1
                 WHERE status = 'recording' AND EXISTS (SELECT 1 FROM chunks WHERE session_id = id)
                 AND (id = ?1 OR (?1 IS NULL AND julianday(?2) - julianday(updated_at) >= ?3))",
                params![id, now, ABANDONED_AFTER_DAYS],
            )
            .map_err(text)?;
        // Nothing was stored for these, so there is nothing to keep.
        conn.execute(
            "DELETE FROM sessions WHERE status = 'recording' AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = id)
             AND (id = ?1 OR (?1 IS NULL AND julianday(?2) - julianday(updated_at) >= ?3))",
            params![id, now, ABANDONED_AFTER_DAYS],
        )
        .map_err(text)?;
        Ok(saved > 0)
    }

    /// Transcribes the oldest waiting part. The database is free while the model works.
    /// Returns whether there was a part. An error leaves the part waiting.
    fn transcribe_next(&self, stt: &dyn Transcriber, crashes: &Crashes) -> Result<bool, Fault> {
        let next: Option<(String, i64, bool, i64)> = self
            .conn()
            .query_row(
                "SELECT c.session_id, c.seq, s.webm, COALESCE(a.count, 0) FROM chunks c JOIN sessions s ON s.id = c.session_id
                 LEFT JOIN attempts a ON a.session_id = c.session_id AND a.seq = c.seq
                 WHERE c.text IS NULL AND NOT c.failed ORDER BY s.started_at, s.id, c.seq LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(text)?;
        let Some((id, seq, webm, died)) = next else { return Ok(false) };
        let work = Work::Part { store: self.clone(), id: id.clone(), seq };
        // The app has died on this part each time. Its audio stays, and the person can try again.
        if died >= MAX_CRASHES {
            self.conn().execute("UPDATE chunks SET failed = 1 WHERE session_id = ?1 AND seq = ?2", params![id, seq]).map_err(text)?;
            work.forget()?;
            return Ok(true);
        }
        if !crashes.begin(work)? {
            return Ok(false);
        }
        // Bad audio must not stop the worker, which serves every person.
        let attempt = std::panic::AssertUnwindSafe(|| self.transcribe_part(&id, seq, webm, stt));
        let done = std::panic::catch_unwind(attempt).unwrap_or_else(|_| Err("transcription stopped".into()));
        // A part that was deleted meanwhile updates no row.
        let saved = match done {
            Ok((words, duration_ms)) => {
                let sealed = self.seal(words.as_bytes(), &format!("part/{id}/{seq}"))?;
                self.conn()
                    .execute(
                        "UPDATE chunks SET text = ?3, duration_ms = COALESCE(?4, duration_ms) WHERE session_id = ?1 AND seq = ?2",
                        params![id, seq, sealed, duration_ms],
                    )
                    .map(drop)
                    .map_err(|e| Fault::from(text(e)))
            }
            // A model that no longer works is not the fault of this part.
            Err(_) => check_model(stt).and_then(|()| {
                self.conn()
                    .execute("UPDATE chunks SET failed = 1 WHERE session_id = ?1 AND seq = ?2", params![id, seq])
                    .map(drop)
                    .map_err(|e| text(e).into())
            }),
        };
        crashes.end()?;
        saved.map(|()| true)
    }

    /// The words of one part, and its duration when only decoding could tell it.
    fn transcribe_part(&self, id: &str, seq: i64, webm: bool, stt: &dyn Transcriber) -> Result<(String, Option<i64>), String> {
        let audio = self.audio(id, seq)?.ok_or("audio is missing")?;
        if !webm {
            return stt.transcribe(&[audio.to_vec()]).map(|words| (words, None)).map_err(text);
        }
        // One segment fills the model's 30-second window.
        let segments = decode_webm(&audio, 30)?;
        let mut words = Vec::new();
        for wav in &segments {
            words.push(stt.transcribe(std::slice::from_ref(wav)).map_err(text)?.trim().to_owned());
        }
        Ok((words.join(" "), Some(segments.iter().filter_map(|wav| wav_duration_ms(wav)).sum())))
    }

    /// Makes the transcript of each stopped recording that has no part waiting.
    fn finish(&self, now: &str) -> Result<(), String> {
        let ready: Vec<String> = {
            let conn = self.conn();
            let mut stmt = conn
                .prepare(
                    "SELECT id FROM sessions WHERE status = 'transcribing'
                     AND NOT EXISTS (SELECT 1 FROM chunks WHERE session_id = id AND text IS NULL AND NOT failed)",
                )
                .map_err(text)?;
            stmt.query_map([], |row| row.get(0)).map_err(text)?.collect::<Result<_, _>>().map_err(text)?
        };
        for id in ready {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(text)?;
            let parts: Vec<(i64, Option<Vec<u8>>)> = {
                let mut stmt = tx.prepare("SELECT seq, text FROM chunks WHERE session_id = ?1 ORDER BY seq").map_err(text)?;
                stmt.query_map([&id], |row| Ok((row.get(0)?, row.get(1)?))).map_err(text)?.collect::<Result<_, _>>().map_err(text)?
            };
            let failed = parts.iter().filter(|(_, words)| words.is_none()).count();
            if failed < parts.len() {
                let words = parts
                    .iter()
                    .map(|(seq, words)| match words {
                        Some(words) => self.unseal(words, &format!("part/{id}/{seq}")),
                        None => Ok(MISSING_PART.to_owned()),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let words = words.into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" ");
                let sealed = self.seal(words.as_bytes(), &format!("transcript/{id}"))?;
                tx.execute("INSERT OR REPLACE INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, ?3)", params![id, sealed, now])
                    .map_err(text)?;
            }
            let status = if failed == 0 { "done" } else { "failed" };
            tx.execute("UPDATE sessions SET status = ?2 WHERE id = ?1", params![id, status]).map_err(text)?;
            tx.commit().map_err(text)?;
        }
        Ok(())
    }

    /// Queues the failed parts of a recording again. Audio that has expired cannot be retried.
    fn retry(&self, id: &str) -> Result<bool, String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(text)?;
        let queued = tx
            .execute(
                "UPDATE chunks SET failed = 0 WHERE session_id = ?1 AND failed
                 AND EXISTS (SELECT 1 FROM sessions WHERE id = ?1 AND status = 'failed')",
                [id],
            )
            .map_err(text)?;
        if queued > 0 {
            tx.execute("UPDATE sessions SET status = 'transcribing' WHERE id = ?1", [id]).map_err(text)?;
        }
        tx.commit().map_err(text)?;
        Ok(queued > 0)
    }

    /// One saved part in its original format. Expiry is checked on every read, not only when
    /// audio is deleted. A live recording cannot be played or downloaded.
    fn saved_part(&self, session_id: &str, seq: i64, now: &str) -> Result<Option<AudioPart>, String> {
        let found: Option<(bool, String, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT s.webm, s.status, s.stopped_at FROM sessions s JOIN chunks c ON c.session_id = s.id
                 WHERE s.id = ?1 AND c.seq = ?2",
                params![session_id, seq],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(text)?;
        let Some((webm, status, stopped_at)) = found else { return Ok(None) };
        // Only a finished recording plays, also when its transcription failed. A finished
        // state without a valid stop time is corrupt, and is reported without its audio.
        if status == "recording" {
            return Ok(None);
        }
        if !matches!(status.as_str(), "transcribing" | "done" | "failed") {
            return Err("corrupt session state".into());
        }
        let Some(stopped_at) = stopped_at.as_deref() else { return Err("corrupt session state".into()) };
        let Ok(stopped) = chrono::DateTime::parse_from_rfc3339(stopped_at) else { return Err("corrupt session state".into()) };
        let Ok(now) = chrono::DateTime::parse_from_rfc3339(now) else { return Err("invalid timestamp".into()) };
        let days = self.retention_days().map_err(text)?;
        // Same threshold as purge_expired_audio (julianday(now) - julianday
        // (stopped_at) >= days), computed in seconds with checked arithmetic
        // so a huge stored setting cannot overflow or panic.
        if status == "done"
            && days > 0
            && let Some(threshold) = days.checked_mul(86_400)
            && now.timestamp().saturating_sub(stopped.timestamp()) >= threshold
        {
            return Ok(None);
        }
        Ok(self.audio(session_id, seq)?.map(|audio| (webm, audio)))
    }

    fn read_chunk(&self, session_id: &str, seq: i64, now: &str) -> Result<Option<Vec<u8>>, String> {
        let Some((webm, audio)) = self.saved_part(session_id, seq, now)? else { return Ok(None) };
        let wav = if webm { decode_webm(&audio, MAX_WEBM_PART_SECONDS)?.into_iter().next() } else { Some(audio.to_vec()) };
        Ok(wav.filter(|bytes| wav_duration_ms(bytes).is_some()))
    }

    /// Each saved part, with its start time if earlier parts have been decoded.
    fn playback_segments(&self, id: &str) -> rusqlite::Result<Vec<(i64, Option<i64>)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.seq, CASE WHEN MIN(c.duration_ms) OVER earlier = 0 THEN NULL ELSE COALESCE(SUM(c.duration_ms) OVER earlier, 0) END
             FROM chunks c JOIN sessions s ON s.id = c.session_id
             WHERE c.session_id = ?1 AND s.status IN ('transcribing', 'done', 'failed')
             WINDOW earlier AS (ORDER BY c.seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) ORDER BY c.seq",
        )?;
        stmt.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
    }

    /// Each recording whose transcript contains the words of `phrase` together, newest first.
    // ponytail: opens every transcript of one person for each search; the sealed text has no
    // index. If this gets slow, keep the words in memory while the person is signed in.
    fn find(&self, phrase: &str) -> Result<Vec<TranscriptHit>, String> {
        let wanted: Vec<String> = words(phrase).map(|(_, word)| word).collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<(String, String, Vec<u8>)> = {
            let conn = self.conn();
            let mut stmt = conn
                .prepare(
                    "SELECT s.id, s.started_at, t.text FROM transcripts t JOIN sessions s ON s.id = t.session_id ORDER BY s.started_at DESC, s.id",
                )
                .map_err(text)?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(text)?.collect::<Result<_, _>>().map_err(text)?
        };
        let mut hits = Vec::new();
        for (session_id, started_at, sealed) in rows {
            let transcript = self.unseal(&sealed, &format!("transcript/{session_id}"))?;
            let found: Vec<(usize, String)> = words(&transcript).collect();
            if let Some(at) = found.windows(wanted.len()).position(|run| run.iter().map(|(_, word)| word).eq(&wanted)) {
                let start = found[at.saturating_sub(8)].0;
                let end = found.get(at + wanted.len() + 16).map_or(transcript.len(), |(end, _)| *end);
                let excerpt =
                    format!("{}{}{}", if start > 0 { "…" } else { "" }, transcript[start..end].trim(), if end < transcript.len() { "…" } else { "" });
                hits.push(TranscriptHit { session_id, started_at, excerpt });
            }
        }
        Ok(hits)
    }

    fn get_transcript(&self, session_id: &str) -> Result<Option<String>, String> {
        let sealed: Option<Vec<u8>> = self
            .conn()
            .query_row("SELECT text FROM transcripts WHERE session_id = ?1", params![session_id], |r| r.get(0))
            .optional()
            .map_err(text)?;
        sealed.map(|sealed| self.unseal(&sealed, &format!("transcript/{session_id}"))).transpose()
    }

    /// This person's recordings, newest first.
    fn recordings(&self) -> rusqlite::Result<Vec<Recording>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT s.id, s.started_at, s.updated_at, s.status, s.interrupted, COALESCE(SUM(c.duration_ms), 0),
                    COUNT(c.seq), COUNT(c.text), EXISTS (SELECT 1 FROM transcripts WHERE session_id = s.id)
             FROM sessions s LEFT JOIN chunks c ON c.session_id = s.id
             WHERE s.consent_shown_at IS NOT NULL GROUP BY s.id ORDER BY s.started_at DESC, s.id",
        )?;
        stmt.query_map([], |row| {
            Ok(Recording {
                id: row.get(0)?,
                started_at: row.get(1)?,
                updated_at: row.get(2)?,
                status: row.get(3)?,
                interrupted: row.get(4)?,
                duration_ms: row.get(5)?,
                parts: row.get(6)?,
                parts_done: row.get(7)?,
                transcript: row.get(8)?,
                waiting_for_model: false,
            })
        })?
        .collect()
    }

    fn list_sessions(&self) -> Result<Vec<String>, String> {
        let guard = self.conn();
        let mut stmt = guard.prepare("SELECT id FROM sessions ORDER BY started_at DESC").map_err(text)?;
        stmt.query_map([], |r| r.get(0)).map_err(text)?.collect::<Result<Vec<_>, _>>().map_err(text)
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
        let days = self.retention_days().map_err(text)?;
        if days <= 0 {
            return Ok(());
        }
        let expired: Vec<String> = {
            let conn = self.conn();
            // Only audio with a finished transcript expires. A recording that waits or failed
            // keeps its audio until it is transcribed or its owner deletes it.
            let mut stmt = conn
                .prepare(
                    "SELECT DISTINCT s.id FROM sessions s JOIN chunks c ON c.session_id = s.id
                     WHERE s.status = 'done' AND julianday(?1) - julianday(s.stopped_at) >= ?2",
                )
                .map_err(text)?;
            stmt.query_map(params![now, days], |row| row.get(0)).map_err(text)?.collect::<Result<_, _>>().map_err(text)?
        };
        expired.iter().try_for_each(|id| self.delete_audio(id, false))
    }

    fn purge(&self, session_id: &str) -> Result<(), String> {
        self.delete_audio(session_id, true)
    }

    /// Deletes a recording's audio, and with `everything` also its words and its row.
    fn delete_audio(&self, session_id: &str, everything: bool) -> Result<(), String> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(text)?;
        let parts: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT seq FROM chunks WHERE session_id = ?1").map_err(text)?;
            stmt.query_map([session_id], |row| row.get(0)).map_err(text)?.collect::<Result<_, _>>().map_err(text)?
        };
        for seq in parts {
            remove_file(&self.audio_path(session_id, seq))?;
        }
        tx.execute("DELETE FROM chunks WHERE session_id = ?1", [session_id]).map_err(text)?;
        tx.execute("DELETE FROM attempts WHERE session_id = ?1", [session_id]).map_err(text)?;
        if everything {
            tx.execute("DELETE FROM transcripts WHERE session_id = ?1", [session_id]).map_err(text)?;
            tx.execute("DELETE FROM sessions WHERE id = ?1", [session_id]).map_err(text)?;
        }
        tx.commit().map_err(text)
    }
}

/// The words of a text in lower case, each with its start position.
fn words(text: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let mut rest = 0;
    std::iter::from_fn(move || {
        let start = rest + text[rest..].find(char::is_alphanumeric)?;
        let end = text[start..].find(|c: char| !c.is_alphanumeric()).map_or(text.len(), |length| start + length);
        rest = end;
        Some((start, text[start..end].to_lowercase()))
    })
}

/// Decodes one complete WebM file to WAV segments of at most `segment_seconds`.
fn decode_webm(webm: &[u8], segment_seconds: usize) -> Result<Vec<Vec<u8>>, String> {
    use linchpin_stt::webm::{DecodeError, DecodeLimits, decode_webm_opus};
    let limits = DecodeLimits {
        max_input_bytes: MAX_CHUNK_BYTES,
        // Counted at the 48 kHz that Opus decodes to. The segments are at 16 kHz.
        max_decoded_samples: 48_000 * MAX_WEBM_PART_SECONDS,
        max_segment_samples: 16_000 * segment_seconds,
    };
    match decode_webm_opus(webm, &limits) {
        Ok(decoded) => Ok(decoded.segments.into_iter().map(|segment| segment.wav).collect()),
        // Stop can leave a last part that is too short to hold sound.
        Err(DecodeError::NoAudio) => Ok(Vec::new()),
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
    shared: Arc<Shared>,
    /// Tells the transcription thread that there may be work.
    wake: mpsc::Sender<()>,
}

#[derive(Deserialize)]
struct StartQuery {
    #[serde(default)]
    require_complete_upload: bool,
    #[serde(default)]
    webm: bool,
}

async fn start(Extension(s): Extension<CaptureSession>, Query(query): Query<StartQuery>) -> axum::response::Response {
    // Not 404: the browser ends a recording on an answer that will not change.
    if s.shared.status().health != Health::Ready {
        return unavailable();
    }
    let now = now();
    let mut raw = [0_u8; 16];
    if getrandom::fill(&mut raw).is_err() {
        return storage_error();
    }
    let id = format!("{:032x}", u128::from_be_bytes(raw));
    on_storage_thread(move || match s.store.start_session(&id, &now, query.require_complete_upload, query.webm) {
        Ok(true) => (StatusCode::CREATED, axum::Json(serde_json::json!({"id": id, "status": "recording"}))).into_response(),
        Ok(false) => (StatusCode::INSUFFICIENT_STORAGE, "storage for recordings is full").into_response(),
        Err(_) => storage_error(),
    })
    .await
}

async fn consent(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    let now = now();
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
        Some("audio/webm" | "audio/webm;codecs=opus") => {
            if body.is_empty() || chunk.seq >= MAX_WEBM_PARTS {
                return err("invalid WebM chunk");
            }
            0
        }
        _ => return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
    };
    if chunk.seq < 0 || chunk.duration_ms != duration_ms {
        return err("invalid chunk metadata");
    }
    // The browser keeps the part and sends it again.
    if s.store.cipher.is_none() {
        return unavailable();
    }
    on_storage_thread(move || match s.store.add_chunk(&id, chunk.seq, &body, duration_ms, &now()) {
        Ok(true) => {
            let _ = s.wake.send(());
            (StatusCode::CREATED, axum::Json(serde_json::json!({"seq": chunk.seq}))).into_response()
        }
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

/// Ends the recording. Transcription continues without the browser.
async fn stop(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || accepted(&s, s.store.stop(&id, &now()), "the recording needs consent and a complete upload before Stop")).await
}

/// Saves what arrived from a recording that its browser cannot finish.
async fn finish(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || accepted(&s, s.store.finish_interrupted(Some(&id), &now()), "there is no unfinished recording with audio")).await
}

async fn retry(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || accepted(&s, s.store.retry(&id), "there is no audio to transcribe again")).await
}

fn accepted(s: &CaptureSession, result: Result<bool, String>, refusal: &'static str) -> axum::response::Response {
    match result {
        Ok(true) => {
            let _ = s.wake.send(());
            (StatusCode::ACCEPTED, axum::Json(serde_json::json!({"status": "transcribing"}))).into_response()
        }
        Ok(false) => (StatusCode::CONFLICT, refusal).into_response(),
        Err(_) => storage_error(),
    }
}

async fn recordings(Extension(s): Extension<CaptureSession>) -> axum::response::Response {
    on_storage_thread(move || match s.store.recordings() {
        Ok(mut recordings) => {
            let status = s.shared.status();
            for item in &mut recordings {
                item.waiting_for_model = item.status == "transcribing" && (status.health != Health::Ready || status.problem.is_some());
            }
            axum::Json(recordings).into_response()
        }
        Err(_) => storage_error(),
    })
    .await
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
    let now = now();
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
        let now = now();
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

async fn download_transcript(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || match s.store.get_transcript(&id) {
        Ok(Some(transcript)) => attachment("text/plain; charset=utf-8", "attachment; filename=recording-transcript.txt", transcript.into()),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => storage_error(),
    })
    .await
}

fn attachment(kind: &'static str, disposition: &'static str, body: axum::body::Body) -> axum::response::Response {
    use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
    ([(CONTENT_TYPE, kind), (CONTENT_DISPOSITION, disposition), (X_CONTENT_TYPE_OPTIONS, "nosniff")], body).into_response()
}

/// The ZIP writer runs on a blocking thread. Only a bounded number of writes can wait for the
/// browser, and the archive never touches disk. A disconnected client stops the writer.
struct AudioOutput(tokio::sync::mpsc::Sender<io::Result<axum::body::Bytes>>);

impl Write for AudioOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.blocking_send(Ok(axum::body::Bytes::copy_from_slice(bytes))).map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_audio_zip(
    store: &Store,
    id: &str,
    first: (i64, AudioPart),
    remaining: impl Iterator<Item = (i64, Option<i64>)>,
    output: AudioOutput,
) -> Result<(), String> {
    let mut zip = zip::ZipWriter::new_stream(output);
    let mut write = |seq, (webm, audio): AudioPart| -> Result<(), String> {
        let ext = if webm { "webm" } else { "wav" };
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file(format!("part-{:04}.{ext}", seq + 1), options).map_err(text)?;
        zip.write_all(&audio).map_err(text)
    };
    write(first.0, first.1)?;
    for (seq, _) in remaining {
        // If expiry or deletion happened after the download began, do not return a partial archive.
        let part = store.saved_part(id, seq, &now())?.ok_or("the recording changed during download")?;
        write(seq, part)?;
    }
    zip.finish().map(drop).map_err(text)
}

async fn download_audio(Extension(s): Extension<CaptureSession>, Path(id): Path<String>) -> axum::response::Response {
    on_storage_thread(move || {
        let mut parts = match s.store.playback_segments(&id) {
            Ok(parts) => parts.into_iter(),
            Err(_) => return storage_error(),
        };
        let Some((seq, _)) = parts.next() else { return StatusCode::NOT_FOUND.into_response() };
        let first = match s.store.saved_part(&id, seq, &now()) {
            Ok(Some(part)) => part,
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(_) => return storage_error(),
        };
        let (send, mut receive) = tokio::sync::mpsc::channel(2);
        tokio::task::spawn_blocking(move || {
            if write_audio_zip(&s.store, &id, (seq, first), parts, AudioOutput(send.clone())).is_err() {
                let _ = send.blocking_send(Err(io::Error::other("Recording download did not finish")));
            }
        });
        let body = axum::body::Body::from_stream(futures_util::stream::poll_fn(move |cx| receive.poll_recv(cx)));
        attachment("application/zip", "attachment; filename=recording-audio.zip", body)
    })
    .await
}

async fn search(
    Extension(s): Extension<CaptureSession>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Response {
    on_storage_thread(move || match q.get("q") {
        Some(phrase) => match s.store.find(phrase) {
            Ok(hits) => axum::Json(hits.into_iter().map(|hit| (hit.session_id, hit.excerpt)).collect::<Vec<_>>()).into_response(),
            Err(_) => storage_error(),
        },
        None => err("missing q"),
    })
    .await
}

async fn sessions(Extension(s): Extension<CaptureSession>) -> axum::response::Response {
    on_storage_thread(move || {
        let now = now();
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

/// One recording in the person's list. A duration counts only the parts that are decoded.
#[derive(Serialize)]
struct Recording {
    id: String,
    started_at: String,
    updated_at: String,
    status: String,
    interrupted: bool,
    duration_ms: i64,
    parts: i64,
    parts_done: i64,
    transcript: bool,
    waiting_for_model: bool,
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
        self.store.find(phrase)
    }

    /// How long this person's audio is kept, in days. Zero keeps it until they delete it.
    pub(crate) fn retention_days(&self) -> Result<i64, String> {
        self.store.retention_days().map_err(|e| e.to_string())
    }

    /// Saves the choice, then deletes audio that is already older than it.
    pub(crate) fn set_retention_days(&self, days: i64) -> Result<(), String> {
        let now = now();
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
        .route("/sessions/{id}/finish", post(finish))
        .route("/sessions/{id}/retry", post(retry))
        .route("/recordings", get(recordings))
        .route("/sessions/{id}/audio", get(playback))
        .route("/sessions/{id}/transcript", get(transcript))
        .route("/sessions/{id}/audio/download", get(download_audio))
        .route("/sessions/{id}/transcript/download", get(download_transcript))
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

fn unavailable() -> axum::response::Response {
    (StatusCode::SERVICE_UNAVAILABLE, "Recordings are not available yet").into_response()
}

const DATABASE: &str = "recordings.sqlite";
/// The database of the 2026 trial. Its words and audio are not encrypted.
const TRIAL_DATABASE: &str = "capture.sqlite";

/// Whether the server can record and transcribe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    /// The first check of the speech model has not ended.
    Loading,
    /// This is final until the app restarts, so that a later error never takes Record away.
    Ready,
    Unavailable(Problem),
}

/// Why Record does not work, as an administrator may see it. The error itself goes to the
/// server log only, because it can hold paths of the server and of other people's folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The speech model is missing, damaged or fails.
    Model,
    /// The app died each time that it checked the model.
    ModelStops,
    /// The recording folder or a database in it cannot be used.
    Folder,
    /// `capture.key` is missing or cannot be read.
    Key,
    /// The folder holds the unencrypted data of the trial version.
    TrialRecordings,
    /// The worker did not start.
    Service,
}

/// A problem with the error that caused it.
#[derive(Debug)]
struct Fault {
    problem: Problem,
    detail: String,
}

impl Fault {
    fn new(problem: Problem, detail: impl std::fmt::Display) -> Self {
        Self { problem, detail: detail.to_string() }
    }
}

/// An error that names no other problem is one of the folder.
impl From<String> for Fault {
    fn from(detail: String) -> Self {
        Self::new(Problem::Folder, detail)
    }
}

pub(crate) struct Status {
    pub(crate) health: Health,
    /// A speech model that stopped working after it was ready. Parts wait for it.
    pub(crate) problem: Option<Problem>,
    /// `None` when the folder cannot be used. `Some(None)` when only the key is unavailable.
    storage: Option<Option<Arc<Cipher>>>,
}

struct Shared {
    status: Mutex<Status>,
    crashes: Crashes,
    retry_requested: AtomicBool,
}

impl Shared {
    fn status(&self) -> MutexGuard<'_, Status> {
        lock(&self.status)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Work that can kill the app, for example when it needs more memory than there is. It is
/// counted on disk before it starts and forgotten when it ends, so only a death leaves a count.
#[derive(Default)]
struct Crashes(Mutex<Running>);

#[derive(Default)]
struct Running {
    work: Option<Work>,
    stopping: bool,
}

enum Work {
    /// The check of the model. The text identifies the model files, so that new files start again.
    Check {
        marker: PathBuf,
        model: String,
    },
    Part {
        store: Store,
        id: String,
        seq: i64,
    },
}

/// How often the app died while it checked these model files.
fn check_crashes(marker: &FsPath, model: &str) -> i64 {
    let saved = fs::read_to_string(marker).unwrap_or_default();
    saved.split_once(' ').filter(|(_, saved)| *saved == model).and_then(|(count, _)| count.parse().ok()).unwrap_or(0)
}

impl Work {
    fn count(&self, change: i64) -> Result<(), String> {
        match self {
            Self::Check { marker, model } => match check_crashes(marker, model) + change {
                count if count > 0 => fs::write(marker, format!("{count} {model}")).map_err(text),
                _ => remove_file(marker),
            },
            Self::Part { store, id, seq } => store
                .conn()
                .execute(
                    "INSERT INTO attempts (session_id, seq, count) VALUES (?1, ?2, ?3)
                     ON CONFLICT (session_id, seq) DO UPDATE SET count = count + ?3",
                    params![id, seq, change],
                )
                .map(drop)
                .map_err(text),
        }
    }

    fn forget(&self) -> Result<(), String> {
        match self {
            Self::Check { marker, .. } => remove_file(marker),
            Self::Part { store, id, seq } => {
                store.conn().execute("DELETE FROM attempts WHERE session_id = ?1 AND seq = ?2", params![id, seq]).map(drop).map_err(text)
            }
        }
    }
}

impl Crashes {
    /// `false` when the app is stopping, and then the work must not start.
    fn begin(&self, work: Work) -> Result<bool, String> {
        let mut running = lock(&self.0);
        if running.stopping {
            return Ok(false);
        }
        work.count(1)?;
        running.work = Some(work);
        Ok(true)
    }

    fn end(&self) -> Result<(), String> {
        lock(&self.0).work.take().map_or(Ok(()), |work| work.forget())
    }

    /// A requested stop is not a death: takes back the count of the work that it interrupts.
    fn stop(&self) {
        let mut running = lock(&self.0);
        running.stopping = true;
        if let Some(work) = running.work.take()
            && let Err(e) = work.count(-1)
        {
            eprintln!("capture: the interrupted work could not be noted: {e}");
        }
    }
}

/// One second of silence. A model that cannot turn this into text cannot transcribe.
fn check_model(stt: &dyn Transcriber) -> Result<(), Fault> {
    const DATA: u32 = 32_000;
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + DATA).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\x00\x7d\0\0\x02\0\x10\0data");
    wav.extend_from_slice(&DATA.to_le_bytes());
    wav.resize(wav.len() + DATA as usize, 0);
    let check = std::panic::AssertUnwindSafe(|| stt.transcribe(std::slice::from_ref(&wav)).map(drop).map_err(text));
    std::panic::catch_unwind(check)
        .unwrap_or_else(|_| Err("the model stopped with an internal error".into()))
        .map_err(|e| Fault::new(Problem::Model, e))
}

/// The Whisper model in `capture.model_dir`.
struct ModelDir {
    dir: PathBuf,
    model: linchpin_stt::candle_whisper::CandleTranscriber,
}

const MODEL_FILES: [&str; 3] = ["config.json", "tokenizer.json", "model.safetensors"];

impl Transcriber for ModelDir {
    fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, TranscribeError> {
        if let Some(file) = MODEL_FILES.iter().find(|file| !self.dir.join(file).is_file()) {
            return Err(TranscribeError(format!("capture.model_dir is missing {file}")));
        }
        self.model.transcribe(chunks)
    }
}

/// The sizes and times of the model files.
fn model_identity(dir: &FsPath) -> String {
    MODEL_FILES
        .iter()
        .map(|file| {
            let Ok(meta) = fs::metadata(dir.join(file)) else { return "-".to_owned() };
            let changed = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
            format!("{}.{changed}", meta.len())
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[derive(Clone)]
pub struct Capture {
    data_dir: PathBuf,
    shared: Arc<Shared>,
    wake: mpsc::Sender<()>,
}

impl Capture {
    /// Never refuses a bad folder or model, because the rest of the app must still start.
    pub fn open(config: crate::config::CaptureConfig) -> Result<Self, String> {
        let model = linchpin_stt::candle_whisper::CandleTranscriber::new(config.model_dir.clone());
        let stt = Arc::new(ModelDir { dir: config.model_dir.clone(), model });
        Self::start(&config.data_dir, Some(config.model_dir), stt, RECHECK)
    }

    /// Capture with another transcriber, which tests use in place of a model.
    pub fn with_transcriber(root: &FsPath, stt: Arc<dyn Transcriber>, recheck: Duration) -> Result<Self, String> {
        Self::start(root, None, stt, recheck)
    }

    fn start(root: &FsPath, model_dir: Option<PathBuf>, stt: Arc<dyn Transcriber>, recheck: Duration) -> Result<Self, String> {
        let data_dir = root.join("staff");
        let shared = Arc::new(Shared {
            status: Mutex::new(Status { health: Health::Loading, problem: None, storage: None }),
            crashes: Crashes::default(),
            retry_requested: AtomicBool::new(false),
        });
        let (wake, work) = mpsc::channel();
        let mut worker = Worker { root: root.to_path_buf(), model_dir, shared: shared.clone(), stt, recheck, lock: None, logged: String::new() };
        // Storage opens now, so that recordings can be listed while the model is checked.
        if let Err(fault) = worker.open_storage() {
            worker.unavailable(fault);
        }
        if let Err(error) = std::thread::Builder::new().name("capture-transcribe".into()).spawn(move || worker.run(&work)) {
            eprintln!("capture: cannot start the worker: {error}");
            let mut status = shared.status();
            status.storage = None;
            status.health = Health::Unavailable(Problem::Service);
        }
        Ok(Self { data_dir, shared, wake })
    }

    pub fn health(&self) -> Health {
        self.shared.status().health.clone()
    }

    /// Why Record does not work, for an administrator.
    pub(crate) fn problem(&self) -> Option<Problem> {
        let status = self.shared.status();
        match status.health {
            Health::Unavailable(why) => Some(why),
            _ => status.problem,
        }
    }

    /// Schedule an immediate retry without doing model work on the request thread.
    pub(crate) fn retry_model(&self) -> bool {
        {
            let status = self.shared.status();
            if status.health == Health::Ready && status.problem.is_none() {
                return false;
            }
        }
        self.shared.retry_requested.store(true, Ordering::Release);
        self.wake.send(()).is_ok()
    }

    /// Call when the process is asked to stop, so that the work it interrupts is not counted
    /// as a crash. The work continues after the next start.
    pub fn stop(&self) {
        self.shared.crashes.stop();
    }

    fn person_dir(&self, user_id: &str) -> PathBuf {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        self.data_dir.join(URL_SAFE_NO_PAD.encode(Sha256::digest(user_id.as_bytes())))
    }

    pub(crate) fn session(&self, user_id: &str) -> Result<CaptureSession, String> {
        let cipher = self.shared.status().storage.clone().ok_or("capture storage is unavailable")?;
        let dir = self.person_dir(user_id);
        let store = Store::open(&dir.join(DATABASE), &dir.join("audio"), cipher)?;
        Ok(CaptureSession { store, shared: self.shared.clone(), wake: self.wake.clone() })
    }

    /// Whether this person has anything in storage that the Recordings page can list.
    pub(crate) fn has_recordings(&self, user_id: &str) -> Result<bool, String> {
        Ok(self.person_dir(user_id).join(DATABASE).try_exists().map_err(text)?
            && !self.session(user_id)?.store.recordings().map_err(text)?.is_empty())
    }
}

fn people(data_dir: &FsPath) -> Result<Vec<PathBuf>, String> {
    fs::read_dir(data_dir).map_err(text)?.map(|entry| entry.map(|entry| entry.path()).map_err(text)).collect()
}

/// Whether any person has audio or words that only the key can open.
fn has_sealed_data(data_dir: &FsPath) -> Result<bool, String> {
    for person in people(data_dir)? {
        match fs::read_dir(person.join("audio")) {
            Ok(mut files) => {
                if files.next().transpose().map_err(text)?.is_some() {
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(text(e)),
        }
        let database = person.join(DATABASE);
        if database.try_exists().map_err(text)? {
            let conn = Connection::open(&database).map_err(text)?;
            let found: bool =
                conn.query_row("SELECT EXISTS (SELECT 1 FROM chunks) OR EXISTS (SELECT 1 FROM transcripts)", [], |row| row.get(0)).map_err(text)?;
            if found {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The key of the folder. A new key is made only when nothing was sealed with an earlier one.
fn open_key(root: &FsPath) -> Result<Cipher, Fault> {
    let path = root.join("capture.key");
    if matches!(fs::symlink_metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) && has_sealed_data(&root.join("staff"))? {
        return Err(Fault::new(
            Problem::Key,
            "capture.key is missing, and there are recordings that only it can open. Put the key back from a backup, or delete the recordings",
        ));
    }
    linchpin_sealed_store::load_or_create_key(&path, root).map(|key| Cipher::new(&key)).map_err(|e| Fault::new(Problem::Key, e))
}

/// One thread transcribes for everyone, because the model uses every processor core.
struct Worker {
    root: PathBuf,
    model_dir: Option<PathBuf>,
    shared: Arc<Shared>,
    stt: Arc<dyn Transcriber>,
    recheck: Duration,
    /// Held here, so that a new process waits until this one stops writing.
    lock: Option<linchpin_sealed_store::StateLock>,
    /// The last error that went to the log, so that each check does not repeat it.
    logged: String,
}

impl Worker {
    /// Opens the folder, and its key if it can. Without the key the folder is still usable
    /// for lists and deletion, and the error says why the key is not.
    fn open_storage(&mut self) -> Result<(), Fault> {
        let data_dir = self.root.join("staff");
        linchpin_sealed_store::ensure_private_dir(&self.root).map_err(text)?;
        linchpin_sealed_store::ensure_private_dir(&data_dir).map_err(text)?;
        if self.lock.is_none() {
            self.lock = Some(linchpin_sealed_store::acquire_state_lock(&self.root).map_err(text)?);
        }
        for person in people(&data_dir)? {
            if person.join(TRIAL_DATABASE).exists() {
                let detail = format!("{} holds trial recordings that are not encrypted. Move them out of capture.data_dir", person.display());
                return Err(Fault::new(Problem::TrialRecordings, detail));
            }
        }
        match open_key(&self.root) {
            Ok(cipher) => {
                self.shared.status().storage = Some(Some(Arc::new(cipher)));
                Ok(())
            }
            Err(why) => {
                self.shared.status().storage = Some(None);
                Err(why)
            }
        }
    }

    fn unavailable(&mut self, fault: Fault) {
        if self.logged != fault.detail {
            eprintln!("capture: unavailable: {:?}: {}", fault.problem, fault.detail);
            self.logged = fault.detail;
        }
        self.shared.status().health = Health::Unavailable(fault.problem);
    }

    /// Tries to make Capture ready. A failure is reported, and tried again later.
    fn check(&mut self) {
        match self.open_storage().and_then(|()| self.check_guarded()) {
            Ok(true) => self.shared.status().health = Health::Ready,
            Ok(false) => {}
            Err(fault) => self.unavailable(fault),
        }
    }

    /// Checks the model, unless that has killed the app each time. `false` when stopping.
    fn check_guarded(&self) -> Result<bool, Fault> {
        let marker = self.root.join("model-check");
        let model = self.model_dir.as_deref().map(model_identity).unwrap_or_default();
        if check_crashes(&marker, &model) >= MAX_CRASHES {
            let detail = format!(
                "Linchpin stopped {MAX_CRASHES} times while it checked the speech model, perhaps because there is not enough memory. Replace the model, or delete {} to try again",
                marker.display()
            );
            return Err(Fault::new(Problem::ModelStops, detail));
        }
        if !self.shared.crashes.begin(Work::Check { marker, model })? {
            return Ok(false);
        }
        let checked = check_model(self.stt.as_ref());
        self.shared.crashes.end()?;
        checked.map(|()| true)
    }

    /// Works at start, when a part or Stop arrives, and each hour for expired audio. Work that
    /// a restart interrupted is still in the database, so the first pass continues it.
    fn run(mut self, work: &mpsc::Receiver<()>) {
        let mut checked: Option<Instant> = None;
        loop {
            let retry = self.shared.retry_requested.swap(false, Ordering::AcqRel);
            let ready = self.shared.status().health == Health::Ready;
            if !ready && (retry || checked.is_none_or(|at| at.elapsed() >= self.recheck)) {
                self.check();
                checked = Some(Instant::now());
            } else if ready && retry {
                let result = self.check_guarded();
                self.shared.status().problem = result.err().map(|fault| {
                    eprintln!("capture: the speech model check failed: {:?}: {}", fault.problem, fault.detail);
                    fault.problem
                });
            }
            self.pass();
            let waiting = {
                let status = self.shared.status();
                status.health != Health::Ready || status.problem.is_some()
            };
            let pause = if waiting { self.recheck } else { Duration::from_secs(3600) };
            if matches!(work.recv_timeout(pause), Err(mpsc::RecvTimeoutError::Disconnected)) {
                return;
            }
            while work.try_recv().is_ok() {}
        }
    }

    fn pass(&self) {
        let (ready, storage) = {
            let status = self.shared.status();
            (status.health == Health::Ready, status.storage.clone())
        };
        let Some(cipher) = storage else { return };
        self.each_person(&cipher, |store| {
            store.finish_interrupted(None, &now())?;
            store.purge_expired_audio(&now()).map(|()| false)
        });
        if cipher.is_none() {
            return;
        }
        let failure = std::cell::RefCell::new(None);
        // One part for each person in turn, so that a long meeting does not hold up the rest.
        while self.each_person(&cipher, |store| {
            // Without a working model the parts wait.
            let worked = if ready { store.transcribe_next(self.stt.as_ref(), &self.shared.crashes) } else { Ok(false) };
            if let Err(fault) = &worked {
                *failure.borrow_mut() = Some(fault.problem);
            }
            store.finish(&now())?;
            worked.map_err(|fault| format!("{:?}: {}", fault.problem, fault.detail))
        }) {}
        if ready {
            self.shared.status().problem = failure.into_inner();
        }
    }

    /// Whether any person had work. One person's damaged store does not stop the others.
    fn each_person(&self, cipher: &Option<Arc<Cipher>>, step: impl Fn(&Store) -> Result<bool, String>) -> bool {
        let people = people(&self.root.join("staff")).unwrap_or_default();
        let mut worked = false;
        for dir in people {
            let result = Store::open(&dir.join(DATABASE), &dir.join("audio"), cipher.clone()).and_then(|store| step(&store));
            match result {
                Ok(did) => worked |= did,
                Err(e) => eprintln!("capture: a person's recordings could not be processed: {e}"),
            }
        }
        worked
    }
}

fn remove_file(path: &FsPath) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_stt::TestTranscriber;

    const TONE: &[u8] = include_bytes!("../tests/fixtures/capture-tone.webm");

    fn open(dir: &FsPath) -> Store {
        Store::open(&dir.join("db.sqlite"), &dir.join("audio"), Some(Arc::new(Cipher::new(&[7; 32])))).unwrap()
    }

    fn tmp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path());
        (dir, store)
    }

    fn transcribe(store: &Store, stt: &dyn Transcriber) {
        while store.transcribe_next(stt, &Crashes::default()).unwrap() {}
        store.finish("2026-12-21T00:01:00Z").unwrap();
    }

    fn stop_and_transcribe(store: &Store, id: &str, now: &str) -> Option<String> {
        if !store.stop(id, now).unwrap() {
            return None;
        }
        transcribe(store, &TestTranscriber);
        store.get_transcript(id).unwrap()
    }

    /// Fails for a part whose first byte is in `0`, and panics for `!`.
    struct Fails(&'static [u8]);

    impl Transcriber for Fails {
        fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
            assert_ne!(chunks[0][0], b'!');
            if self.0.contains(&chunks[0][0]) { Err(linchpin_stt::TranscribeError("synthetic".into())) } else { TestTranscriber.transcribe(chunks) }
        }
    }

    #[test]
    fn stop_requires_a_complete_upload_and_replays_success() {
        let (dir, store) = tmp_store();
        let peer = open(dir.path());
        let now = "2026-12-21T00:00:00Z";
        store.start_session("s1", now, true, false).unwrap();
        store.mark_consent("s1", now).unwrap();
        assert!(store.add_chunk("s1", 0, b"hello", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!peer.complete_upload("s1", 3).unwrap());
        // A count match alone would accept a gap followed by a later sequence.
        assert!(store.add_chunk("s1", 2, b"end", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!peer.complete_upload("s1", 2).unwrap());
        assert!(!peer.stop("s1", now).unwrap());
        assert!(peer.get_transcript("s1").unwrap().is_none());
        assert!(peer.find("hello").unwrap().is_empty());

        assert!(store.add_chunk("s1", 1, b"middle", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!peer.stop("s1", now).unwrap());
        assert!(peer.complete_upload("s1", 3).unwrap());
        assert!(store.complete_upload("s1", 3).unwrap());
        assert!(!store.complete_upload("s1", 2).unwrap());
        assert!(store.add_chunk("s1", 2, b"end", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!store.add_chunk("s1", 2, b"BAD", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!store.add_chunk("s1", 3, b"late", 100, "2026-12-21T00:00:30Z").unwrap());

        assert_eq!(stop_and_transcribe(&peer, "s1", now).unwrap(), "5 6 3");
        assert_eq!(stop_and_transcribe(&store, "s1", now).unwrap(), "5 6 3");
        assert_eq!(store.find("6").unwrap().len(), 1);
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
    fn find_reads_the_text_as_words() {
        let (_dir, store) = tmp_store();
        for (id, at, text) in [
            ("old", "2026-12-01T09:00:00Z", "The lease ends in \"March\" next year."),
            ("new", "2026-12-20T09:00:00Z", "We agreed the lease ends soon."),
        ] {
            store.start_session(id, at, true, false).unwrap();
            let sealed = store.seal(text.as_bytes(), &format!("transcript/{id}")).unwrap();
            store.conn().execute("INSERT INTO transcripts (session_id, text, created_at) VALUES (?1, ?2, ?3)", params![id, sealed, at]).unwrap();
        }
        let found = |phrase: &str| store.find(phrase).unwrap().into_iter().map(|hit| hit.session_id).collect::<Vec<_>>();
        assert_eq!(found("LEASE ends"), ["new", "old"], "newest first");
        assert_eq!(found("in \"march"), ["old"]);
        for syntax in ["\"", "lease OR", "NEAR(", "text:lease", "agreed NOT lease", "*", ""] {
            assert!(found(syntax).is_empty(), "{syntax} is text, not a query");
        }
        assert!(store.find("agreed").unwrap()[0].excerpt.contains("We agreed"));
    }

    #[test]
    fn search_finds_transcript() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        store.add_chunk("s1", 0, b"hello", 100, "2026-12-21T00:00:30Z").unwrap();
        stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").unwrap();
        // TestTranscriber emits "5" for a 5-byte chunk; search for it.
        assert_eq!(store.find("5").unwrap().len(), 1);
    }

    #[test]
    fn restart_preserves_recording_and_purge_removes_audio_and_rows() {
        let (dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        assert!(store.add_chunk("s1", 0, b"abc", 100, "2026-12-21T00:00:30Z").unwrap());
        drop(store);

        let audio = dir.path().join("audio");
        let store = open(dir.path());
        assert_eq!(stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").unwrap(), "3");
        store.purge("s1").unwrap();
        assert!(audio.read_dir().unwrap().next().is_none());
        assert!(store.find("3").unwrap().is_empty());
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
            assert!(store.add_chunk(id, 0, b"abc", 100, "2026-12-21T00:00:30Z").unwrap());
            stop_and_transcribe(&store, id, date).unwrap();
        }
        store.set_retention_days(30).unwrap();
        store.purge_expired_audio("2026-12-22T00:00:00Z").unwrap();
        assert!(!dir.path().join("audio/old-0.bin").exists());
        assert!(dir.path().join("audio/new-0.bin").exists());
        assert!(store.get_transcript("old").unwrap().is_some());
        store.set_retention_days(0).unwrap();
        store.purge_expired_audio("2027-12-22T00:00:00Z").unwrap();
        assert!(dir.path().join("audio/new-0.bin").exists());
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
        assert!(store.add_chunk("s1", 0, &wav, 2, "2026-12-21T00:00:30Z").unwrap());
        // In-flight recording audio is not committed for playback.
        assert!(store.read_chunk("s1", 0, "2026-12-21T00:00:02Z").unwrap().is_none());
        assert!(store.read_chunk("s1", 1, "2026-12-21T00:00:02Z").unwrap().is_none());
        assert!(store.read_chunk("missing", 0, "2026-12-21T00:00:02Z").unwrap().is_none());
        stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").unwrap();
        assert_eq!(store.read_chunk("s1", 0, "2026-12-21T00:01:01Z").unwrap().as_deref(), Some(wav.as_slice()));
        store.set_retention_days(1).unwrap();
        // Past retention, but no listing/purge has run: read is still refused.
        assert!(store.read_chunk("s1", 0, "2026-12-23T00:01:00Z").unwrap().is_none());
        assert_eq!(store.find("108").unwrap().len(), 1, "transcript stays searchable");
    }

    #[test]
    fn audio_of_a_failed_transcription_outlives_retention() {
        let (dir, store) = tmp_store();
        let at = "2026-01-01T00:00:00Z";
        let later = "2026-12-01T00:00:00Z";
        let wav = synthetic_wav(&[b'x'; 64]);
        recorded_at(&store, "s1", false, &[], at);
        assert!(store.add_chunk("s1", 0, &wav, 2, at).unwrap());
        store.complete_upload("s1", 1).unwrap();
        store.stop("s1", at).unwrap();
        /// Fails for the uploaded part, but not for the silence that checks the model.
        struct Rejects(usize);
        impl Transcriber for Rejects {
            fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
                if chunks[0].len() == self.0 { Err(linchpin_stt::TranscribeError("synthetic".into())) } else { TestTranscriber.transcribe(chunks) }
            }
        }
        transcribe(&store, &Rejects(wav.len()));
        assert_eq!(status(&store, "s1"), "failed");
        store.set_retention_days(1).unwrap();
        store.purge_expired_audio(later).unwrap();
        assert!(dir.path().join("audio/s1-0.bin").exists());
        assert!(store.read_chunk("s1", 0, later).unwrap().is_some());
        // Once it has a transcript, the audio expires as usual.
        assert!(store.retry("s1").unwrap());
        transcribe(&store, &TestTranscriber);
        store.purge_expired_audio(later).unwrap();
        assert!(!dir.path().join("audio/s1-0.bin").exists());
    }

    #[test]
    fn huge_retention_setting_does_not_expire_or_panic() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        let wav = synthetic_wav(&[7; 64]);
        assert!(store.add_chunk("s1", 0, &wav, 2, "2026-12-21T00:00:30Z").unwrap());
        stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").unwrap();
        store.set_retention_days(i64::MAX).unwrap();
        assert_eq!(store.read_chunk("s1", 0, "9999-12-31T00:00:00Z").unwrap().as_deref(), Some(wav.as_slice()));
    }

    #[test]
    fn consent_required_before_chunk() {
        let (_dir, store) = tmp_store();
        store.start_session("s1", "2026-12-21T00:00:00Z", false, false).unwrap();
        assert!(!store.add_chunk("s1", 0, b"abc", 100, "2026-12-21T00:00:30Z").unwrap());
        store.mark_consent("s1", "2026-12-21T00:00:01Z").unwrap();
        assert!(store.add_chunk("s1", 0, b"abc", 100, "2026-12-21T00:00:30Z").unwrap());
        assert!(!store.add_chunk("s1", 0, b"duplicate", 100, "2026-12-21T00:00:30Z").unwrap());
    }

    fn recorded(store: &Store, id: &str, webm: bool, parts: &[&[u8]]) {
        recorded_at(store, id, webm, parts, "2026-12-21T00:00:00Z");
    }

    fn recorded_at(store: &Store, id: &str, webm: bool, parts: &[&[u8]], at: &str) {
        store.start_session(id, at, true, webm).unwrap();
        store.mark_consent(id, at).unwrap();
        for (seq, part) in parts.iter().enumerate() {
            assert!(store.add_chunk(id, seq as i64, part, i64::from(!webm) * 100, at).unwrap());
        }
    }

    fn status(store: &Store, id: &str) -> String {
        store.recordings().unwrap().into_iter().find(|r| r.id == id).unwrap().status
    }

    #[test]
    fn words_and_audio_are_not_readable_on_disk() {
        let (dir, store) = tmp_store();
        recorded(&store, "s1", false, &[b"PRIVILEGED AUDIO"]);
        store.complete_upload("s1", 1).unwrap();
        struct Words;
        impl Transcriber for Words {
            fn transcribe(&self, _: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
                Ok("PRIVILEGED WORDS".into())
            }
        }
        // Check while the part is waiting to be joined, and again after.
        store.transcribe_next(&Words, &Crashes::default()).unwrap();
        for _ in 0..2 {
            let mut files = vec![dir.path().join("audio/s1-0.bin")];
            files.extend(fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()));
            assert!(files.len() > 1);
            for file in files {
                assert!(!fs::read(&file).unwrap().windows(10).any(|w| w == b"PRIVILEGED"), "{}", file.display());
            }
            store.stop("s1", "2026-12-21T00:01:00Z").unwrap();
            store.finish("2026-12-21T00:01:00Z").unwrap();
        }
        assert_eq!(store.get_transcript("s1").unwrap().as_deref(), Some("PRIVILEGED WORDS"));
        // A sealed record opens only as itself.
        fs::copy(dir.path().join("audio/s1-0.bin"), dir.path().join("audio/s1-1.bin")).unwrap();
        assert!(store.audio("s1", 1).is_err());
    }

    #[test]
    fn webm_parts_are_transcribed_as_they_arrive_and_play_as_wav() {
        let (_dir, store) = tmp_store();
        recorded(&store, "s1", true, &[TONE, TONE]);
        transcribe(&store, &TestTranscriber);
        assert_eq!(status(&store, "s1"), "recording", "a transcript waits for Stop");
        // The receipt can be lost after the part is transcribed.
        assert!(store.add_chunk("s1", 1, TONE, 0, "2026-12-21T00:00:40Z").unwrap());
        assert!(store.complete_upload("s1", 2).unwrap());
        assert!(stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").is_some());
        assert_eq!(status(&store, "s1"), "done");
        let segments = store.playback_segments("s1").unwrap();
        assert!(segments.len() == 2 && segments[0].1 == Some(0), "{segments:?}");
        let offset = segments[1].1.expect("the earlier part was decoded");
        assert!(offset > 900, "{segments:?}");
        let wav = store.read_chunk("s1", 1, "2026-12-21T00:01:01Z").unwrap().unwrap();
        assert_eq!(wav_duration_ms(&wav), Some(offset));
    }

    #[test]
    fn a_failed_part_keeps_the_rest_and_can_be_retried() {
        let (_dir, store) = tmp_store();
        recorded(&store, "s1", false, &[b"one", b"xx", b"!"]);
        store.complete_upload("s1", 3).unwrap();
        store.stop("s1", "2026-12-21T00:01:00Z").unwrap();
        transcribe(&store, &Fails(b"x"));
        assert_eq!(status(&store, "s1"), "failed");
        assert_eq!(store.get_transcript("s1").unwrap().unwrap(), format!("3 {MISSING_PART} {MISSING_PART}"));
        assert!(store.retry("s1").unwrap());
        transcribe(&store, &TestTranscriber);
        assert_eq!(store.get_transcript("s1").unwrap().unwrap(), "3 2 1");
        assert!(status(&store, "s1") == "done" && !store.retry("s1").unwrap());
    }

    #[test]
    fn an_abandoned_recording_is_saved_and_says_so() {
        let (_dir, store) = tmp_store();
        recorded(&store, "s1", false, &[b"abc"]);
        recorded(&store, "empty", false, &[]);
        store.finish_interrupted(None, "2026-12-21T01:00:00Z").unwrap();
        assert_eq!(status(&store, "s1"), "recording", "a long break in the connection is not the end");
        store.finish_interrupted(None, "2026-12-22T01:00:00Z").unwrap();
        transcribe(&store, &TestTranscriber);
        let saved = store.recordings().unwrap();
        assert!(saved.len() == 1 && saved[0].interrupted && saved[0].status == "done");
        assert_eq!(store.get_transcript("s1").unwrap().as_deref(), Some("3"));
    }

    #[test]
    fn full_storage_refuses_a_new_recording() {
        let (_dir, store) = tmp_store();
        let start = |id: &str| store.start_session(id, "2026-12-21T00:00:00Z", true, false).unwrap();
        recorded(&store, "s1", false, &[b"abc"]);
        store.complete_upload("s1", 1).unwrap();
        stop_and_transcribe(&store, "s1", "2026-12-21T00:01:00Z").unwrap();
        store.conn().execute("UPDATE sessions SET size_bytes = ?1", [MAX_PERSON_BYTES]).unwrap();
        assert!(!start("s2"));
        // Expired audio keeps its row and its words, but uses no storage.
        store.delete_audio("s1", false).unwrap();
        // A recording in progress can still grow to its limit.
        for n in 0..MAX_PERSON_BYTES / MAX_RECORDING_BYTES {
            assert!(start(&format!("open{n}")));
        }
        assert!(!start("s2"));
        assert!(store.mark_consent("open0", "2026-12-21T00:00:01Z").unwrap().is_some());
        assert!(store.add_chunk("open0", 0, b"abc", 100, "2026-12-21T00:00:30Z").unwrap());
    }

    /// Tries until `step` gives a value. The limit is long, because the worker waits for the disk
    /// and other tests can keep the disk busy.
    fn wait_for<T>(mut step: impl FnMut() -> Option<T>) -> T {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(value) = step() {
                return value;
            }
            assert!(std::time::Instant::now() < limit, "the capture worker took too long");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn start(root: &FsPath, stt: Arc<dyn Transcriber>) -> Capture {
        Capture::with_transcriber(root, stt, Duration::from_millis(20)).unwrap()
    }

    fn ready(capture: &Capture) {
        wait_for(|| (capture.health() == Health::Ready).then_some(()));
    }

    fn why_unavailable(capture: &Capture) -> Problem {
        wait_for(|| match capture.health() {
            Health::Unavailable(why) => Some(why),
            _ => None,
        })
    }

    #[test]
    fn work_continues_after_a_restart_and_trial_data_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().join("capture");
        let open = || {
            // The worker lets go of the folder a moment after the last handle closes.
            let capture = start(&root, Arc::new(TestTranscriber));
            ready(&capture);
            capture
        };
        let first = open();
        let session = first.session("person").unwrap();
        // The worker runs now, and it removes a recording that looks abandoned.
        recorded_at(&session.store, "s1", false, &[b"abc"], &now());
        session.store.complete_upload("s1", 1).unwrap();
        session.store.stop("s1", &now()).unwrap();
        // No wake: this is what a crash leaves behind.
        drop((first, session));
        let second = open();
        let store = second.session("person").unwrap().store;
        wait_for(|| store.get_transcript("s1").unwrap());
        assert_eq!(status(&store, "s1"), "done");
        drop((second, store));
        let person = people(&root.join("staff")).unwrap().remove(0);
        fs::write(person.join(TRIAL_DATABASE), b"").unwrap();
        let third = start(&root, Arc::new(TestTranscriber));
        wait_for(|| (why_unavailable(&third) == Problem::TrialRecordings).then_some(()));
        assert!(third.session("person").is_err());
    }

    /// A model that fails until it is repaired.
    #[derive(Default)]
    struct Repairable(std::sync::atomic::AtomicBool);

    impl Transcriber for Repairable {
        fn transcribe(&self, chunks: &[Vec<u8>]) -> Result<String, linchpin_stt::TranscribeError> {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                TestTranscriber.transcribe(chunks)
            } else {
                Err(linchpin_stt::TranscribeError("synthetic damage".into()))
            }
        }
    }

    /// A stopped recording of one part, made as an earlier run of the app left it.
    fn waiting_recording(root: &FsPath) {
        let capture = start(root, Arc::new(Repairable::default()));
        let store = capture.session("person").unwrap().store;
        recorded_at(&store, "s1", false, &[b"abc"], &now());
        store.complete_upload("s1", 1).unwrap();
        store.stop("s1", &now()).unwrap();
        drop(capture);
        wait_for(|| linchpin_sealed_store::acquire_state_lock(root).ok().map(drop));
    }

    #[test]
    fn parts_wait_for_a_bad_model_and_follow_its_repair_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("capture");
        waiting_recording(&root);
        let model = Arc::new(Repairable::default());
        let capture = start(&root, model.clone());
        assert_eq!(why_unavailable(&capture), Problem::Model);
        let store = capture.session("person").unwrap().store;
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(status(&store, "s1"), "transcribing", "a waiting part is not a failed part");
        model.0.store(true, std::sync::atomic::Ordering::SeqCst);
        ready(&capture);
        wait_for(|| store.get_transcript("s1").unwrap());
        // A later failure of the model neither takes Record away nor fails the part.
        model.0.store(false, std::sync::atomic::Ordering::SeqCst);
        recorded_at(&store, "s2", false, &[b"abcd"], &now());
        store.complete_upload("s2", 1).unwrap();
        store.stop("s2", &now()).unwrap();
        capture.wake.send(()).unwrap();
        wait_for(|| capture.problem());
        assert_eq!((capture.health(), status(&store, "s2")), (Health::Ready, "transcribing".into()));
        model.0.store(true, std::sync::atomic::Ordering::SeqCst);
        wait_for(|| store.get_transcript("s2").unwrap());
    }

    #[test]
    fn retry_rechecks_the_model_and_returns_when_already_ready() {
        let dir = tempfile::tempdir().unwrap();
        let model = Arc::new(Repairable::default());
        let capture = Capture::with_transcriber(&dir.path().join("capture"), model.clone(), Duration::from_secs(3600)).unwrap();
        why_unavailable(&capture);
        model.0.store(true, Ordering::SeqCst);
        assert!(capture.retry_model());
        ready(&capture);

        let (sent, reply) = mpsc::channel();
        let retry = std::thread::spawn(move || sent.send(capture.retry_model()).unwrap());
        assert!(!reply.recv_timeout(Duration::from_secs(10)).unwrap());
        retry.join().unwrap();
    }

    #[test]
    fn a_damaged_model_is_found_before_any_recording() {
        let dir = tempfile::tempdir().unwrap();
        for file in MODEL_FILES {
            fs::write(dir.path().join(file), b"damaged").unwrap();
        }
        let capture = Capture::open(crate::config::CaptureConfig { data_dir: dir.path().join("capture"), model_dir: dir.path().into() }).unwrap();
        assert_eq!(why_unavailable(&capture), Problem::Model);
        assert!(capture.session("person").unwrap().store.recordings().unwrap().is_empty());
    }

    #[test]
    fn a_missing_key_is_not_replaced_while_recordings_need_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("capture");
        waiting_recording(&root);
        let key = root.join("capture.key");
        let saved = fs::read(&key).unwrap();
        fs::remove_file(&key).unwrap();
        let capture = start(&root, Arc::new(TestTranscriber));
        assert_eq!(why_unavailable(&capture), Problem::Key);
        assert!(!key.exists());
        let store = capture.session("person").unwrap().store;
        assert_eq!(status(&store, "s1"), "transcribing", "the list still works");
        linchpin_sealed_store::atomic_write(&root, &key, &saved).unwrap();
        ready(&capture);
        let store = capture.session("person").unwrap().store;
        assert_eq!(wait_for(|| store.get_transcript("s1").unwrap()), "3");
        // Once the recordings are deleted, nothing needs the old key.
        store.purge("s1").unwrap();
        drop(capture);
        fs::remove_file(&key).unwrap();
        ready(&start(&root, Arc::new(TestTranscriber)));
        assert!(key.exists());
    }

    fn begin_part(crashes: &Crashes, store: &Store) {
        assert!(crashes.begin(Work::Part { store: store.clone(), id: "s1".into(), seq: 0 }).unwrap());
    }

    #[test]
    fn a_part_that_keeps_killing_the_app_is_failed_and_keeps_its_audio() {
        let (dir, store) = tmp_store();
        recorded(&store, "s1", false, &[b"abc"]);
        store.complete_upload("s1", 1).unwrap();
        store.stop("s1", "2026-12-21T00:01:00Z").unwrap();
        // Requested stops in the middle of the part do not count.
        for _ in 0..MAX_CRASHES * 2 {
            let crashes = Crashes::default();
            begin_part(&crashes, &store);
            crashes.stop();
            assert!(!crashes.begin(Work::Part { store: store.clone(), id: "s1".into(), seq: 0 }).unwrap());
        }
        // A death is work that begins and never ends.
        for _ in 0..MAX_CRASHES - 1 {
            begin_part(&Crashes::default(), &store);
        }
        let crashes = Crashes::default();
        begin_part(&crashes, &store);
        transcribe(&store, &TestTranscriber);
        assert_eq!(status(&store, "s1"), "failed");
        assert!(dir.path().join("audio/s1-0.bin").exists());
        assert!(store.retry("s1").unwrap());
        transcribe(&store, &TestTranscriber);
        assert_eq!(status(&store, "s1"), "done", "the person's retry starts a new count");
    }

    #[test]
    fn a_model_check_that_keeps_killing_the_app_is_not_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("capture");
        ready(&start(&root, Arc::new(TestTranscriber)));
        let marker = root.join("model-check");
        for _ in 0..MAX_CRASHES {
            Work::Check { marker: marker.clone(), model: String::new() }.count(1).unwrap();
        }
        let capture = start(&root, Arc::new(TestTranscriber));
        wait_for(|| (why_unavailable(&capture) == Problem::ModelStops).then_some(()));
        fs::remove_file(&marker).unwrap();
        ready(&capture);
    }
}
