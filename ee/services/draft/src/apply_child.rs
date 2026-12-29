//! Apply and the export of a Word file in a child process with hard limits (lawyerlabs/linchpin-ops#83). The Word reader can use
//! far more memory than its input, so the parent never runs it on an uploaded file. The child is the
//! same binary with a private argument. It gets the input on stdin and answers on stdout: `D` and
//! the document, `W` and the fields that Apply could not change before the document, or `R` and the
//! refusal as JSON.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::{Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use linchpin_draft_contract::Contract;
use linchpin_draft_document::{self as document, Input};
use rustix::process::{DumpableBehavior, Resource, Rlimit, Signal, set_dumpable_behavior, setrlimit};
use serde::{Deserialize, Serialize};

use crate::audit::AuditEvent;
use crate::docx::{MAX_DOCX_BYTES, check_docx};
use crate::error::Error;
use crate::ids::Id;
use crate::records::{ContentValues, ProceedingLink, ValuesFrom};
use crate::store::{Store, document_refused, embedded_release, recorded_document, resolve};

/// The private first argument. `main` calls [`child_main`] when it sees it, before anything else.
pub const CHILD_ARG: &str = "--apply-child";
pub const MAX_CHILDREN: usize = 2;
/// Address space of one child.
pub const MEMORY_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
pub const CPU_LIMIT_SECONDS: u64 = 20;
/// Longer than the CPU limit: only a hang or a very busy server comes to this limit.
pub const WALL_LIMIT: Duration = Duration::from_secs(40);
/// How long an Apply waits for a free child before it is refused as unavailable.
pub const QUEUE_LIMIT: Duration = Duration::from_secs(5);

/// The list of fields that Apply could not change. It has names of the content only.
const MAX_DISCONNECTED_BYTES: usize = 64 * 1024;
/// The kind, the length of the list, the list and the document.
const MAX_ANSWER_BYTES: usize = 1 + 4 + MAX_DISCONNECTED_BYTES + MAX_DOCX_BYTES;

/// Every refusal the child can send. An unknown code is a broken child.
const CODES: [&str; 21] = [
    "block_changed",
    "block_missing",
    "block_repeated",
    "field_changed",
    "field_moved",
    "field_not_used",
    "layout_version",
    "missing_value",
    "not_docx",
    "numbering",
    "part_changed",
    "part_missing",
    "part_moved",
    "part_repeated",
    "prompt_left",
    "template_version",
    "unbalanced",
    "unknown_tag",
    "unreadable_content",
    "values",
    "write",
];

/// What the child needs besides the DOCX. The contract and the release are in the binary.
#[derive(Serialize, Deserialize)]
pub(crate) struct ApplyInput {
    pub template_slug: String,
    pub template_version: u32,
    pub layout: BTreeMap<String, u32>,
    pub saved: ContentValues,
    pub values: ContentValues,
}

/// One Apply between [`Store::apply_prepare`] and [`Store::apply_finish`].
#[must_use]
pub struct ApplyJob {
    pub(crate) started: AuditEvent,
    pub(crate) expected: u64,
    pub(crate) link: Option<ProceedingLink>,
    pub(crate) input: ApplyInput,
    pub(crate) docx: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Refusal {
    code: String,
    at: String,
}

/// A field with a new value, in a staff paragraph that has the old value and lost the field's control.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disconnected {
    pub block: String,
    pub field: String,
}

/// The answer of one child.
#[derive(Debug)]
pub struct Rebuilt {
    pub docx: Vec<u8>,
    pub disconnected: Vec<Disconnected>,
}

/// One Apply that is saved.
#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    pub revision: u64,
    pub disconnected: Vec<Disconnected>,
}

/// Starts the children. The service has one runner, because the runner counts them.
pub struct ApplyRunner {
    program: PathBuf,
    wall: Duration,
    queue: Duration,
    running: Mutex<usize>,
    freed: Condvar,
}

impl ApplyRunner {
    /// The runner of the service: this binary and the fixed limits.
    pub fn current() -> io::Result<Self> {
        Ok(Self::new(std::env::current_exe()?, WALL_LIMIT, QUEUE_LIMIT))
    }

    /// `program` is an absolute path.
    pub fn new(program: PathBuf, wall: Duration, queue: Duration) -> Self {
        Self { program, wall, queue, running: Mutex::new(0), freed: Condvar::new() }
    }

    /// A whole Apply. The store is locked only to read the inputs and to commit. No free child in
    /// time gives `Unavailable` before the store is read, so a waiting Apply holds no document.
    /// `permit` decides after the child has ended, and `valid` checks that decision again when
    /// the store is locked for the commit. If one of them refuses, the draft does not change.
    #[allow(clippy::too_many_arguments)]
    pub fn apply<T, E: From<Error>>(
        &self,
        store: &Mutex<Store>,
        person: &Id,
        id: &Id,
        expected: u64,
        values: ContentValues,
        from: ValuesFrom,
        permit: impl FnOnce() -> Result<T, E>,
        valid: impl FnOnce(&T) -> Result<(), E>,
    ) -> Result<(Applied, T), E> {
        // A panic is the same as a crash for the store: its files are safe at every step.
        let lock = || store.lock().unwrap_or_else(PoisonError::into_inner);
        let _slot = self.slot()?;
        let mut job = lock().apply_prepare(person, id, expected, values, from)?;
        let Rebuilt { docx, disconnected } = match self.rebuild(&mut job) {
            Ok(rebuilt) => rebuilt,
            Err(error) => return Err(lock().apply_finish(job, Err(error)).err().unwrap_or(Error::Unavailable).into()),
        };
        let permitted = permit();
        let mut store = lock();
        match permitted.and_then(|permit| valid(&permit).map(|()| permit)) {
            Ok(permit) => Ok((Applied { revision: store.apply_finish(job, Ok(docx))?, disconnected }, permit)),
            Err(refused) => {
                // The audit log must not keep an Apply that has no end.
                let _ = store.apply_finish(job, Err(Error::Unavailable));
                Err(refused)
            }
        }
    }

    /// The step between prepare and finish. Takes the DOCX out of the job.
    pub fn run(&self, job: &mut ApplyJob) -> Result<Rebuilt, Error> {
        let _slot = self.slot()?;
        self.rebuild(job)
    }

    /// The file for an export: without the prompts that staff did not replace. A file that has none
    /// comes back unchanged.
    pub fn without_prompts(&self, docx: Vec<u8>) -> Result<Vec<u8>, Error> {
        let _slot = self.slot()?;
        Ok(self.child(None, docx)?.docx)
    }

    fn slot(&self) -> Result<Slot<'_>, Error> {
        let running = self.running.lock().map_err(|_| Error::Unavailable)?;
        let (mut running, _) = self.freed.wait_timeout_while(running, self.queue, |n| *n >= MAX_CHILDREN).map_err(|_| Error::Unavailable)?;
        if *running >= MAX_CHILDREN {
            return Err(Error::Unavailable);
        }
        *running += 1;
        Ok(Slot(self))
    }

    fn rebuild(&self, job: &mut ApplyJob) -> Result<Rebuilt, Error> {
        let docx = std::mem::take(&mut job.docx);
        self.child(Some(&job.input), docx)
    }

    /// Runs a child with the input of an Apply, or without one for an export.
    fn child(&self, input: Option<&ApplyInput>, docx: Vec<u8>) -> Result<Rebuilt, Error> {
        // Validate before the document library can expand or parse an upload.
        check_docx(&docx)?;
        let header = serde_json::to_vec(&input).map_err(|_| Error::Unavailable)?;
        let (status, answer) = self.exchange(header, docx)?;
        let rebuilt = read_answer(status, answer)?;
        check_docx(&rebuilt.docx)?;
        Ok(rebuilt)
    }

    /// Runs one child to its end. Two threads move the data, so neither pipe can block the other
    /// or the time limit. They end when the child is gone.
    fn exchange(&self, header: Vec<u8>, docx: Vec<u8>) -> Result<(ExitStatus, Vec<u8>), Error> {
        let unavailable = |_| Error::Unavailable;
        let deadline = Instant::now() + self.wall;
        let mut child = Command::new(&self.program)
            .arg(CHILD_ARG)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // A panic message can quote the document.
            .stderr(Stdio::null())
            .spawn()
            .map(Reaped)
            .map_err(unavailable)?;
        let (Some(mut stdin), Some(stdout)) = (child.0.stdin.take(), child.0.stdout.take()) else {
            return Err(Error::Unavailable);
        };
        let length = u32::try_from(header.len()).map_err(|_| Error::Unavailable)?;
        std::thread::Builder::new()
            .spawn(move || {
                // A child that ends early closes the pipe; its status or answer says why.
                let _ = stdin.write_all(&length.to_le_bytes()).and_then(|()| stdin.write_all(&header)).and_then(|()| stdin.write_all(&docx));
            })
            .map_err(unavailable)?;
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .spawn(move || {
                let mut answer = Vec::new();
                let read = stdout.take(MAX_ANSWER_BYTES as u64 + 1).read_to_end(&mut answer);
                let _ = sender.send(read.map(|_| answer));
            })
            .map_err(unavailable)?;
        let answer = receiver.recv_timeout(self.wall).map_err(|_| Error::Unavailable)?.map_err(unavailable)?;
        // `check_docx` has the same code for this size.
        if answer.len() > MAX_ANSWER_BYTES {
            return Err(Error::refused("too_large"));
        }
        loop {
            if let Some(status) = child.0.try_wait().map_err(unavailable)? {
                return Ok((status, answer));
            }
            if Instant::now() >= deadline {
                return Err(Error::Unavailable);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

struct Slot<'a>(&'a ApplyRunner);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        // The count stays correct after a panic elsewhere, so a poisoned lock is still usable.
        *self.0.running.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.0.freed.notify_one();
    }
}

/// Kills and reaps the child on every way out. Both calls do nothing after a normal end.
struct Reaped(Child);
impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A tag, key or slug, never document text.
fn is_name(text: &str) -> bool {
    text.len() <= 128 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.:/".contains(&b))
}

/// The list of fields, and the document after it.
fn read_disconnected(answer: &[u8]) -> Option<Rebuilt> {
    let (length, rest) = answer.split_first_chunk()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok().filter(|n| *n <= MAX_DISCONNECTED_BYTES)?;
    let (list, docx) = rest.split_at_checked(length)?;
    let disconnected: Vec<Disconnected> = serde_json::from_slice(list).ok()?;
    disconnected.iter().all(|d| is_name(&d.block) && is_name(&d.field)).then(|| Rebuilt { docx: docx.to_vec(), disconnected })
}

fn read_answer(status: ExitStatus, mut answer: Vec<u8>) -> Result<Rebuilt, Error> {
    // A failed allocation aborts, a stack that cannot grow gives SEGV, the CPU limit gives XCPU.
    if let Some(signal) = status.signal()
        && [Signal::ABORT, Signal::SEGV, Signal::XCPU].iter().any(|s| s.as_raw() == signal)
    {
        return Err(Error::refused("too_complex"));
    }
    if !status.success() || answer.is_empty() {
        return Err(Error::Unavailable);
    }
    let kind = answer.remove(0);
    match kind {
        b'D' => Ok(Rebuilt { docx: answer, disconnected: Vec::new() }),
        b'W' => read_disconnected(&answer).ok_or(Error::Unavailable),
        b'R' => {
            let refusal: Refusal = serde_json::from_slice(&answer).map_err(|_| Error::Unavailable)?;
            let code = CODES.into_iter().find(|c| *c == refusal.code).ok_or(Error::Unavailable)?;
            if !is_name(&refusal.at) {
                return Err(Error::Unavailable);
            }
            Err(Error::refused_at(code, refusal.at))
        }
        _ => Err(Error::Unavailable),
    }
}

/// The private entry of the binary. It must run before the binary opens a file or starts a thread.
pub fn child_main() -> ExitCode {
    match confine().and_then(|()| answer()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// Sets the limits, soft and hard, before any input is read.
fn confine() -> io::Result<()> {
    check_descriptors()?;
    let limit = |resource, soft, hard| setrlimit(resource, Rlimit { current: Some(soft), maximum: Some(hard) });
    limit(Resource::Core, 0, 0)?;
    // The core limit does not stop a dump to a program (`core_pattern` with a pipe).
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    limit(Resource::As, MEMORY_LIMIT_BYTES, MEMORY_LIMIT_BYTES)?;
    // At the hard limit the kernel sends KILL, not XCPU.
    limit(Resource::Cpu, CPU_LIMIT_SECONDS, CPU_LIMIT_SECONDS + 1)?;
    // From here the child cannot open a file or a socket.
    limit(Resource::Nofile, 3, 3)?;
    Ok(())
}

/// Rust opens every file with close-on-exec, but the service can itself have inherited a file
/// without it. Safe code cannot close such a file here, so the child does not run.
pub fn check_descriptors() -> io::Result<()> {
    let own = PathBuf::from(format!("/proc/{}/fd", std::process::id()));
    for entry in std::fs::read_dir(&own)? {
        let entry = entry?;
        let standard = ["0", "1", "2"].iter().any(|n| entry.file_name() == *n);
        // The listing itself is open during the loop.
        if !standard && std::fs::read_link(entry.path())? != own {
            return Err(io::Error::other("inherited descriptor"));
        }
    }
    Ok(())
}

fn answer() -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut length = [0; 4];
    stdin.read_exact(&mut length)?;
    let mut header = vec![0; u32::from_le_bytes(length) as usize];
    stdin.read_exact(&mut header)?;
    let input: Option<ApplyInput> = serde_json::from_slice(&header)?;
    drop(header);
    let mut docx = Vec::new();
    stdin.read_to_end(&mut docx)?;
    let result = match &input {
        Some(input) => rebuild(input, &docx),
        None => document::without_prompts(&docx)
            .map(|cleaned| Rebuilt { docx: cleaned.unwrap_or(docx), disconnected: Vec::new() })
            .map_err(document_refused),
    };
    let (kind, body) = match result {
        Ok(Rebuilt { docx, disconnected }) if disconnected.is_empty() => (b"D", docx),
        Ok(Rebuilt { docx, disconnected }) => {
            let list = serde_json::to_vec(&disconnected)?;
            let length = u32::try_from(list.len()).map_err(io::Error::other)?;
            (b"W", [&length.to_le_bytes()[..], &list, &docx].concat())
        }
        Err(Error::Refused { code, at }) => (b"R", serde_json::to_vec(&Refusal { code: code.to_owned(), at })?),
        Err(e) => return Err(io::Error::other(e)),
    };
    let mut stdout = io::stdout().lock();
    stdout.write_all(kind)?;
    stdout.write_all(&body)?;
    stdout.flush()
}

fn rebuild(input: &ApplyInput, docx: &[u8]) -> Result<Rebuilt, Error> {
    let contract = Contract::load().map_err(|_| Error::Unavailable)?;
    let doc = recorded_document(&contract, &embedded_release()?, input)?;
    let old = resolve(&contract, &doc, &input.saved)?;
    let new = resolve(&contract, &doc, &input.values)?;
    let applied = document::apply(docx, &Input { contract: &contract, document: &doc, values: &old }, &new).map_err(document_refused)?;
    let disconnected = applied.disconnected.into_iter().map(|d| Disconnected { block: d.block, field: d.field }).collect();
    Ok(Rebuilt { docx: applied.docx, disconnected })
}

#[cfg(test)]
mod tests {
    use super::CODES;

    #[test]
    fn every_refusal_of_the_document_library_has_a_known_code() {
        for source in [
            include_str!("../../../crates/draft-document/src/apply.rs"),
            include_str!("../../../crates/draft-document/src/build.rs"),
            include_str!("../../../crates/draft-document/src/export.rs"),
            include_str!("../../../crates/draft-document/src/layout.rs"),
        ] {
            for rest in source.split("Refused::new(").skip(1) {
                let code = rest.trim_start().strip_prefix('"').and_then(|r| r.split('"').next()).expect("a literal code");
                assert!(CODES.contains(&code), "{code}");
            }
        }
    }
}
