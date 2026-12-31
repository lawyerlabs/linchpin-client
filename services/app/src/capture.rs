//! Staff-scoped Capture persistence and API.

use axum::{
    Extension, Router,
    extract::{Path, Query},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
};
use linchpin_sealed_store::{Cipher, StoreError};
use linchpin_stt::Transcriber;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, mpsc},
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
CREATE TABLE IF NOT EXISTS transcripts (session_id TEXT PRIMARY KEY, text BLOB NOT NULL, created_at TEXT NOT NULL);
";

#[derive(Clone)]
struct Store {
    db: Arc<std::sync::Mutex<Connection>>,
    audio_dir: PathBuf,
    cipher: Arc<Cipher>,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn now() -> String {
    chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339()
}

impl Store {
    fn open(db_path: &FsPath, audio_dir: &FsPath, cipher: Arc<Cipher>) -> Result<Self, String> {
        fs::create_dir_all(audio_dir).map_err(text)?;
        let conn = Connection::open(db_path).map_err(text)?;
        // The transcription thread and requests share this file, and a slow disk holds a write for seconds.
        conn.busy_timeout(std::time::Duration::from_secs(30)).map_err(text)?;
        conn.execute_batch(SCHEMA).map_err(text)?;
        Ok(Self { db: Arc::new(std::sync::Mutex::new(conn)), audio_dir: audio_dir.to_path_buf(), cipher })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn audio_path(&self, session_id: &str, seq: i64) -> PathBuf {
        self.audio_dir.join(format!("{session_id}-{seq}.bin"))
    }

    fn seal(&self, plain: &[u8], record: &str) -> Result<Vec<u8>, String> {
        self.cipher.seal(plain, record.as_bytes()).map_err(text)
    }

    fn unseal(&self, sealed: &[u8], record: &str) -> Result<String, String> {
        String::from_utf8(self.cipher.open(sealed, record.as_bytes()).map_err(text)?.to_vec()).map_err(text)
    }

    /// The stored bytes of one part. `None` when the file is gone.
    fn audio(&self, session_id: &str, seq: i64) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, String> {
        // The sealed record adds a version, a nonce and a tag to the part.
        match linchpin_sealed_store::read_capped(&self.audio_path(session_id, seq), MAX_CHUNK_BYTES + 64) {
            Ok(sealed) => self.cipher.open(&sealed, format!("audio/{session_id}/{seq}").as_bytes()).map(Some).map_err(text),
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
        let sealed = self.cipher.seal(bytes, format!("audio/{session_id}/{seq}").as_bytes()).map_err(text)?;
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
    /// Returns whether there was a part.
    fn transcribe_next(&self, stt: &dyn Transcriber) -> Result<bool, String> {
        let next: Option<(String, i64, bool)> = self
            .conn()
            .query_row(
                "SELECT c.session_id, c.seq, s.webm FROM chunks c JOIN sessions s ON s.id = c.session_id
                 WHERE c.text IS NULL AND NOT c.failed ORDER BY s.started_at, s.id, c.seq LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(text)?;
        let Some((id, seq, webm)) = next else { return Ok(false) };
        // Bad audio must not stop the worker, which serves every person.
        let work = std::panic::AssertUnwindSafe(|| self.transcribe_part(&id, seq, webm, stt));
        let done = std::panic::catch_unwind(work).unwrap_or_else(|_| Err("transcription stopped".into()));
        // A part that was deleted meanwhile updates no row.
        match done {
            Ok((words, duration_ms)) => {
                let sealed = self.seal(words.as_bytes(), &format!("part/{id}/{seq}"))?;
                self.conn().execute(
                    "UPDATE chunks SET text = ?3, duration_ms = COALESCE(?4, duration_ms) WHERE session_id = ?1 AND seq = ?2",
                    params![id, seq, sealed, duration_ms],
                )
            }
            Err(_) => self.conn().execute("UPDATE chunks SET failed = 1 WHERE session_id = ?1 AND seq = ?2", params![id, seq]),
        }
        .map_err(text)?;
        Ok(true)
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

    /// One part as WAV, or `None` when it is absent, still being recorded, or expired. Expiry
    /// is checked here, not only when audio is deleted, so an expired part stays unreadable.
    fn read_chunk(&self, session_id: &str, seq: i64, now: &str) -> Result<Option<Vec<u8>>, String> {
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
        if matches!(status.as_str(), "recording" | "transcribing") {
            return Ok(None);
        }
        if !matches!(status.as_str(), "done" | "failed") {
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
        let Some(audio) = self.audio(session_id, seq)? else { return Ok(None) };
        let wav = if webm { decode_webm(&audio, MAX_WEBM_PART_SECONDS)?.into_iter().next() } else { Some(audio.to_vec()) };
        Ok(wav.filter(|bytes| wav_duration_ms(bytes).is_some()))
    }

    /// Each part that plays, with its start time in the recording.
    fn playback_segments(&self, id: &str) -> rusqlite::Result<Vec<(i64, i64)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT c.seq, COALESCE(SUM(c.duration_ms) OVER (ORDER BY c.seq ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0)
             FROM chunks c JOIN sessions s ON s.id = c.session_id
             WHERE c.session_id = ?1 AND c.duration_ms > 0 AND s.status IN ('done', 'failed')
             ORDER BY c.seq",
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
            remove_audio(&self.audio_path(session_id, seq))?;
        }
        tx.execute("DELETE FROM chunks WHERE session_id = ?1", [session_id]).map_err(text)?;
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

fn remove_audio(path: &FsPath) -> Result<(), String> {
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
        Ok(recordings) => axum::Json(recordings).into_response(),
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

const DATABASE: &str = "recordings.sqlite";
/// The database of the 2026 trial. Its words and audio are not encrypted.
const TRIAL_DATABASE: &str = "capture.sqlite";

#[derive(Clone)]
pub struct Capture {
    data_dir: PathBuf,
    cipher: Arc<Cipher>,
    wake: mpsc::Sender<()>,
}

impl Capture {
    pub fn open(config: crate::config::CaptureConfig) -> Result<Self, String> {
        for file in ["config.json", "tokenizer.json", "model.safetensors"] {
            if !config.model_dir.join(file).is_file() {
                return Err(format!("capture.model_dir is missing {file}"));
            }
        }
        Self::with_transcriber(&config.data_dir, Arc::new(linchpin_stt::candle_whisper::CandleTranscriber::new(config.model_dir)))
    }

    fn with_transcriber(root: &FsPath, stt: Arc<dyn Transcriber>) -> Result<Self, String> {
        let data_dir = root.join("staff");
        linchpin_sealed_store::ensure_private_dir(root).map_err(text)?;
        linchpin_sealed_store::ensure_private_dir(&data_dir).map_err(text)?;
        let lock = linchpin_sealed_store::acquire_state_lock(root).map_err(text)?;
        for person in people(&data_dir)? {
            if person.join(TRIAL_DATABASE).exists() {
                return Err(format!("{} holds trial recordings that are not encrypted. Move them out of capture.data_dir", person.display()));
            }
        }
        let key = linchpin_sealed_store::load_or_create_key(&root.join("capture.key"), root).map_err(text)?;
        let cipher = Arc::new(Cipher::new(&key));
        let (wake, work) = mpsc::channel();
        let worker = Worker { data_dir: data_dir.clone(), cipher: cipher.clone(), stt, _lock: lock };
        std::thread::Builder::new().name("capture-transcribe".into()).spawn(move || worker.run(&work)).map_err(text)?;
        Ok(Self { data_dir, cipher, wake })
    }

    pub(crate) fn session(&self, user_id: &str) -> Result<CaptureSession, String> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        let dir = self.data_dir.join(URL_SAFE_NO_PAD.encode(Sha256::digest(user_id.as_bytes())));
        let store = Store::open(&dir.join(DATABASE), &dir.join("audio"), self.cipher.clone())?;
        Ok(CaptureSession { store, wake: self.wake.clone() })
    }
}

fn people(data_dir: &FsPath) -> Result<Vec<PathBuf>, String> {
    fs::read_dir(data_dir).map_err(text)?.map(|entry| entry.map(|entry| entry.path()).map_err(text)).collect()
}

/// One thread transcribes for everyone, because the model uses every processor core.
struct Worker {
    data_dir: PathBuf,
    cipher: Arc<Cipher>,
    stt: Arc<dyn Transcriber>,
    /// Held here, so that a new process waits until this one stops writing.
    _lock: linchpin_sealed_store::StateLock,
}

impl Worker {
    /// Works at start, when a part or Stop arrives, and each hour for expired audio. Work that
    /// a restart interrupted is still in the database, so the first pass continues it.
    fn run(&self, work: &mpsc::Receiver<()>) {
        loop {
            self.each_person(|store| {
                store.finish_interrupted(None, &now())?;
                store.purge_expired_audio(&now()).map(|()| false)
            });
            // One part for each person in turn, so that a long meeting does not hold up the rest.
            while self.each_person(|store| {
                let worked = store.transcribe_next(self.stt.as_ref())?;
                store.finish(&now()).map(|()| worked)
            }) {}
            if matches!(work.recv_timeout(std::time::Duration::from_secs(3600)), Err(mpsc::RecvTimeoutError::Disconnected)) {
                return;
            }
            while work.try_recv().is_ok() {}
        }
    }

    /// Whether any person had work. One person's damaged store does not stop the others.
    fn each_person(&self, step: impl Fn(&Store) -> Result<bool, String>) -> bool {
        let people = people(&self.data_dir).unwrap_or_default();
        let mut worked = false;
        for dir in people {
            let result = Store::open(&dir.join(DATABASE), &dir.join("audio"), self.cipher.clone()).and_then(|store| step(&store));
            match result {
                Ok(did) => worked |= did,
                Err(e) => eprintln!("capture: a person's recordings could not be processed: {e}"),
            }
        }
        worked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_stt::TestTranscriber;

    const TONE: &[u8] = include_bytes!("../tests/fixtures/capture-tone.webm");

    fn open(dir: &FsPath) -> Store {
        Store::open(&dir.join("db.sqlite"), &dir.join("audio"), Arc::new(Cipher::new(&[7; 32]))).unwrap()
    }

    fn tmp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path());
        (dir, store)
    }

    fn transcribe(store: &Store, stt: &dyn Transcriber) {
        while store.transcribe_next(stt).unwrap() {}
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
        transcribe(&store, &Fails(b"R"));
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
        store.transcribe_next(&Words).unwrap();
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
        assert!(segments.len() == 2 && segments[1].1 > 900, "{segments:?}");
        let wav = store.read_chunk("s1", 1, "2026-12-21T00:01:01Z").unwrap().unwrap();
        assert_eq!(wav_duration_ms(&wav), Some(segments[1].1));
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

    #[test]
    fn work_continues_after_a_restart_and_trial_data_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().join("capture");
        let open = || {
            // The worker lets go of the folder a moment after the last handle closes.
            wait_for(|| Capture::with_transcriber(&root, Arc::new(TestTranscriber)).map_err(|e| assert!(e.contains("in use"), "{e}")).ok())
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
        let refused = wait_for(|| Capture::with_transcriber(&root, Arc::new(TestTranscriber)).err().filter(|e| !e.contains("in use")));
        assert!(refused.contains("not encrypted"));
    }
}
