//! Append-only audit log: segments `audit/{seq:010}.log`, frames of
//! u32 length + sealed event, AAD = segment and index. Each open starts a
//! new segment (created lazily at the first event); after a failed append,
//! the next append rolls to a new segment. A reader accepts an incomplete
//! LAST frame and reports any other damage. A Mutex holds the writer, so
//! concurrent reads are safe.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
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
    Delete,
    Recover,
    Purge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditKind {
    Draft,
    Proceeding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditResult {
    Started,
    Ok,
    Conflict,
    NotFound,
    Refused,
    Damaged,
    Unavailable,
    Unconfirmed,
}

/// Only person, time, action, kind, record id and result. No free text, no
/// names, no file names: the type makes them impossible to pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub person: Id,
    pub at: DateTime<Utc>,
    pub action: AuditAction,
    pub kind: AuditKind,
    pub record_id: Id,
    pub result: AuditResult,
}

pub struct AuditWriter {
    dir: PathBuf,
    cipher: Cipher,
    inner: Mutex<WriterState>,
}

struct WriterState {
    seq: Option<u64>,
    index: u64,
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
                && name.ends_with(".log")
            {
                max = max.max(segment_sequence(name)?);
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
        if st.fault == Some("started") && event.result == AuditResult::Started || st.fault == Some("final") && event.result != AuditResult::Started {
            st.fault = None;
            st.bad = true;
            return Err(Error::Unavailable);
        }
        if st.seq.is_none() || st.bad {
            st.seq = Some(self.next_seq().map_err(|_| Error::Unavailable)?);
            st.index = 0;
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
        } else {
            st.bad = true;
        }
        result
    }

    /// An incomplete frame is accepted only at a segment's tail: a failed
    /// writer always resumes in a new segment. Complete damaged frames fail.
    pub fn read_all(&self) -> Result<Vec<AuditEvent>, Error> {
        let _writer = self.inner.lock().map_err(|_| Error::Unavailable)?;
        let mut segments = Vec::new();
        for entry in std::fs::read_dir(&self.dir).map_err(|_| Error::Unavailable)? {
            let entry = entry.map_err(|_| Error::Unavailable)?;
            if let Some(name) = entry.file_name().to_str()
                && name.ends_with(".log")
            {
                segments.push((segment_sequence(name)?, entry.path()));
            }
        }
        segments.sort_by_key(|(seq, _)| *seq);
        let mut out = Vec::new();
        for (seq, path) in segments {
            let mut file = File::open(&path).map_err(|_| Error::Unavailable)?;
            let mut index = 0u64;
            loop {
                let mut len_buf = [0u8; 4];
                match file.read_exact(&mut len_buf) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(_) => return Err(Error::Unavailable),
                }
                let len = u32::from_be_bytes(len_buf) as usize;
                if len == 0 || len > MAX_AUDIT_FRAME_BYTES {
                    return Err(Error::Damaged);
                }
                let mut data = vec![0u8; len];
                match file.read_exact(&mut data) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(_) => return Err(Error::Unavailable),
                }
                let aad = format!("{seq}:{index}");
                let plain = self.cipher.open(&data, aad.as_bytes()).map_err(|_| Error::Damaged)?;
                out.push(serde_json::from_slice(&plain).map_err(|_| Error::Damaged)?);
                index += 1;
            }
        }
        Ok(out)
    }
}

fn segment_sequence(name: &str) -> Result<u64, Error> {
    let stem = name.strip_suffix(".log").ok_or(Error::Damaged)?;
    if stem.len() != 10 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Damaged);
    }
    stem.parse().map_err(|_| Error::Damaged)
}

pub fn audit_result(e: &Error) -> AuditResult {
    match e {
        Error::Conflict => AuditResult::Conflict,
        Error::NotFound => AuditResult::NotFound,
        Error::Refused { .. } => AuditResult::Refused,
        Error::Damaged => AuditResult::Damaged,
        Error::Unavailable => AuditResult::Unavailable,
        Error::KeyMissing => AuditResult::Unavailable,
        Error::Unconfirmed => AuditResult::Unconfirmed,
    }
}

/// Sealed state file for the purge clock guard.
#[derive(Serialize, Deserialize)]
pub struct PurgeState {
    pub last: DateTime<Utc>,
}

pub fn write_purge_state(cipher: &Cipher, path: &Path, last: DateTime<Utc>) -> Result<(), Error> {
    let json = serde_json::to_vec(&PurgeState { last }).map_err(|_| Error::Unavailable)?;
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
