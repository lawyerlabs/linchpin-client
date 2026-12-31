//! Append-only audit log: segments `audit/{seq:010}.log`, frames of
//! u32 length + sealed event, AAD = segment and index. Each open starts a
//! new segment (created lazily at the first event); after a failed append,
//! or if the segment no longer has the length that this writer left, the next
//! append rolls to a new segment. A reader accepts an incomplete LAST frame,
//! also one that a crash filled with zeros. For other damage it returns the
//! good events and the number of the segment. A Mutex holds the writer, so
//! concurrent reads are safe.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use linchpin_sealed_store::{self as sealed, Cipher};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::ids::Id;

/// More than enough for the fixed-shape event, including its sealed envelope.
pub const MAX_AUDIT_FRAME_BYTES: usize = 4096;
const MAX_SEQUENCE: u64 = 9_999_999_999;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditAction {
    Create,
    Read,
    List,
    Save,
    Apply,
    VersionRead,
    ExportWord,
    ExportPdf,
    ShareWord,
    SharePdf,
    Restore,
    Delete,
    Recover,
    Purge,
    Publish,
    Withdraw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditKind {
    Draft,
    Proceeding,
    /// A firm template. Its events are in their own log, which an older release does not read.
    Template,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditResult {
    Started,
    /// The new content of a draft is written, and now its record is. Has the time of its Started.
    Committing,
    Ok,
    Conflict,
    NotFound,
    Refused,
    Damaged,
    Unavailable,
    Unconfirmed,
}

/// Only person, time, action, kind, record ids, result and revision. No free text, no
/// names, no file names: the type makes them impossible to pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub person: Id,
    pub at: DateTime<Utc>,
    pub action: AuditAction,
    pub kind: AuditKind,
    pub record_id: Id,
    pub result: AuditResult,
    /// The document revision or the firm template version affected by the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// The proceeding that this event links a draft to, or whose change staff did not apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proceeding: Option<Id>,
}

/// The readable events, and the numbers of the segments that are damaged or unreadable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLog {
    pub events: Vec<AuditEvent>,
    pub damaged: Vec<u64>,
}

pub struct AuditWriter {
    dir: PathBuf,
    cipher: Cipher,
    inner: Mutex<WriterState>,
}

struct WriterState {
    seq: Option<u64>,
    index: u64,
    len: u64,
    bad: bool,
    #[cfg(feature = "test-faults")]
    fault: Option<&'static str>,
}

impl AuditWriter {
    pub fn new(dir: PathBuf, cipher: Cipher) -> Self {
        AuditWriter {
            dir,
            cipher,
            inner: Mutex::new(WriterState {
                seq: None,
                index: 0,
                len: 0,
                bad: false,
                #[cfg(feature = "test-faults")]
                fault: None,
            }),
        }
    }

    #[cfg(feature = "test-faults")]
    pub fn set_fault(&self, fault: Option<&'static str>) -> Result<(), Error> {
        self.inner.lock().map_err(|_| Error::Unavailable)?.fault = fault;
        Ok(())
    }

    fn next_seq(&self) -> Result<u64, Error> {
        let mut max = 0u64;
        for entry in std::fs::read_dir(&self.dir).map_err(|_| Error::Unavailable)? {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            if let Some(name) = entry.file_name().to_str()
                && let Some(seq) = segment_sequence(name)
            {
                max = max.max(seq);
            }
        }
        if max == MAX_SEQUENCE {
            return Err(Error::Unavailable);
        }
        Ok(max + 1)
    }

    fn segment_path(&self, seq: u64) -> PathBuf {
        self.dir.join(format!("{seq:010}.log"))
    }

    /// Append one event. On any failed append, abandon that segment.
    pub fn append(&self, event: &AuditEvent) -> Result<(), Error> {
        let mut st = self.inner.lock().map_err(|_| Error::Unavailable)?;
        #[cfg(feature = "test-faults")]
        if st.fault
            == Some(match event.result {
                AuditResult::Started => "started",
                AuditResult::Committing => "committing",
                _ => "final",
            })
        {
            st.fault = None;
            st.bad = true;
            return Err(Error::Unavailable);
        }
        if let Some(seq) = st.seq
            && std::fs::metadata(self.segment_path(seq)).map_or(true, |m| m.len() != st.len)
        {
            st.bad = true;
        }
        if st.seq.is_none() || st.bad {
            st.seq = Some(self.next_seq().map_err(|_| Error::Unavailable)?);
            st.index = 0;
            st.len = 0;
            st.bad = false;
        }
        let seq = st.seq.ok_or(Error::Unavailable)?;
        let aad = format!("{seq}:{}", st.index);
        let json = serde_json::to_vec(event).map_err(|_| {
            st.bad = true;
            Error::Unavailable
        })?;
        let data = self.cipher.seal(&json, aad.as_bytes()).map_err(|_| {
            st.bad = true;
            Error::Unavailable
        })?;
        if data.len() > MAX_AUDIT_FRAME_BYTES {
            st.bad = true;
            return Err(Error::Unavailable);
        }
        let new_segment = st.index == 0;
        let mut options = OpenOptions::new();
        options.create_new(new_segment).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let result = (|| -> Result<(), Error> {
            let mut file = options.open(self.segment_path(seq)).map_err(|_| Error::Unavailable)?;
            file.write_all(&(data.len() as u32).to_be_bytes()).map_err(|_| Error::Unavailable)?;
            #[cfg(feature = "test-faults")]
            if st.fault == Some("append_partial") {
                st.fault = None;
                file.write_all(&data[..data.len() / 2]).map_err(|_| Error::Unavailable)?;
                file.sync_all().map_err(|_| Error::Unavailable)?;
                return Err(Error::Unavailable);
            }
            file.write_all(&data).and_then(|()| file.sync_all()).map_err(|_| Error::Unavailable)?;
            #[cfg(feature = "test-faults")]
            if st.fault == Some("sync") {
                st.fault = None;
                return Err(Error::Unavailable);
            }
            if new_segment {
                sealed::sync_dir(&self.dir).map_err(|_| Error::Unavailable)?;
            }
            Ok(())
        })();
        if result.is_ok() {
            st.index += 1;
            st.len += 4 + data.len() as u64;
        } else {
            st.bad = true;
        }
        result
    }

    /// The good events of every segment, and the numbers of the damaged segments.
    pub fn read_all(&self) -> Result<AuditLog, Error> {
        let _writer = self.inner.lock().map_err(|_| Error::Unavailable)?;
        let mut segments = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(|_| Error::Unavailable)? {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            if let Some(seq) = entry.file_name().to_str().and_then(segment_sequence) {
                segments.push((seq, entry.path()));
            }
        }
        segments.sort_by_key(|(seq, _)| *seq);
        let mut log = AuditLog::default();
        for (seq, path) in segments {
            if !matches!(self.read_segment(seq, &path, &mut log.events), Ok(true)) {
                log.damaged.push(seq);
            }
        }
        Ok(log)
    }

    /// Adds the good events. False: the segment has damage that is not an incomplete last frame.
    fn read_segment(&self, seq: u64, path: &Path, events: &mut Vec<AuditEvent>) -> std::io::Result<bool> {
        let mut file = BufReader::new(File::open(path)?);
        let mut intact = true;
        // A frame whose end is zero is a tail only if nothing but zeros follows it.
        let mut zero_end = false;
        for index in 0u64.. {
            let mut len = [0u8; 4];
            if !read_whole(&mut file, &mut len)? {
                break;
            }
            let len = u32::from_be_bytes(len) as usize;
            if len == 0 {
                return Ok(only_zeros_left(file)? && intact);
            }
            intact &= !zero_end;
            if len > MAX_AUDIT_FRAME_BYTES {
                return Ok(false);
            }
            let mut data = vec![0u8; len];
            if !read_whole(&mut file, &mut data)? {
                break;
            }
            let plain = self.cipher.open(&data, format!("{seq}:{index}").as_bytes()).ok();
            if let Some(event) = plain.and_then(|p| serde_json::from_slice(&p).ok()) {
                events.push(event);
            } else if data[len.saturating_sub(TAG_BYTES)..].iter().all(|b| *b == 0) {
                zero_end = true;
            } else {
                intact = false;
            }
        }
        Ok(intact)
    }
}

/// The end of each frame is an AEAD tag, which is never all zero in a frame that was fully written.
const TAG_BYTES: usize = 16;

/// False at the end of the file, also if a part of `buf` was read.
fn read_whole(file: &mut impl Read, buf: &mut [u8]) -> std::io::Result<bool> {
    match file.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

fn only_zeros_left(file: impl BufRead) -> std::io::Result<bool> {
    for byte in file.bytes() {
        if byte? != 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// None for a name that is not a segment of this log.
fn segment_sequence(name: &str) -> Option<u64> {
    let stem = name.strip_suffix(".log")?;
    if stem.len() != 10 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok()
}

pub fn audit_result(e: &Error) -> AuditResult {
    match e {
        Error::Conflict => AuditResult::Conflict,
        Error::NotFound => AuditResult::NotFound,
        Error::Refused { .. } => AuditResult::Refused,
        Error::Damaged => AuditResult::Damaged,
        Error::Unavailable => AuditResult::Unavailable,
        Error::KeyMissing | Error::StateIncomplete => AuditResult::Unavailable,
        Error::Unconfirmed(_) => AuditResult::Unconfirmed,
    }
}

/// Sealed state file for the purge clock guard: the time of the last pass, and the time
/// since when each pass followed the one before it without a jump of the clock.
#[derive(Serialize, Deserialize)]
pub struct PurgeState {
    pub last: DateTime<Utc>,
    pub trusted_since: DateTime<Utc>,
}

pub fn write_purge_state(cipher: &Cipher, path: &Path, state: &PurgeState) -> Result<(), Error> {
    let json = serde_json::to_vec(state).map_err(|_| Error::Unavailable)?;
    let sealed_bytes = cipher.seal(&json, b"purge-state").map_err(|_| Error::Unavailable)?;
    sealed::atomic_write(path.parent().ok_or(Error::Unavailable)?, path, &sealed_bytes).map_err(|_| Error::Unavailable)
}

pub fn read_purge_state(cipher: &Cipher, path: &Path) -> Result<Option<PurgeState>, Error> {
    let bytes = match sealed::read_capped(path, 4096) {
        Ok(b) => b,
        Err(sealed::StoreError::NotFound) => return Ok(None),
        Err(sealed::StoreError::TooLarge) => return Err(Error::Damaged),
        Err(_) => return Err(Error::Unavailable),
    };
    let plain = cipher.open(&bytes, b"purge-state").map_err(|_| Error::Damaged)?;
    serde_json::from_slice(&plain).map_err(|_| Error::Damaged)
}
