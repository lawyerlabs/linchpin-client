//! Convert (ADR 0020): one PDF or Word file to text on the firm host.
//!
//! The parsers read files that Linchpin did not make, so they never run in this process. Each file
//! gets one child process: the same binary with a private argument, no environment, and hard limits
//! for memory and processor time. After it sets its limits, the child cannot open a file or a
//! socket. The file goes in on stdin and the text comes back on stdout. Nothing is written to disk
//! and nothing is kept after the answer, so there is no stored result to protect, expire or delete.
//!
//! OCR is off: pages without typed text are named as not read.

use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use crate::share::ModuleFiles;
use axum::body::Bytes;
use doc_convert::{Conversion, ConvertError, Kind, Options};
use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::{Semaphore, SemaphorePermit};

/// The private first argument. `main` calls [`child_main`] when it sees it, before anything else.
pub const CHILD_ARG: &str = "--convert-child";
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PAGES: usize = 200;
/// The text of one result, with its marks.
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
/// The same text as JSON. Escapes make it longer.
const MAX_ANSWER_BYTES: u64 = 24 * 1024 * 1024;
/// Address space of one child.
const MEMORY_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
const CPU_LIMIT_SECONDS: u64 = 30;

/// How much this host does at the same time, and for how long.
pub struct Limits {
    /// Files on this host at the same time: in upload, in the queue or in conversion. Each one can
    /// hold [`MAX_FILE_BYTES`] of memory.
    pub files: usize,
    /// Child processes at the same time.
    pub children: usize,
    pub upload: Duration,
    /// How long a complete upload waits for a free child.
    pub queue: Duration,
    /// Longer than the processor limit: only a hang or a very busy host comes to this limit.
    pub wall: Duration,
}

impl Default for Limits {
    /// `queue` and `wall` together stay below the 60 seconds that a proxy waits for an answer.
    fn default() -> Self {
        Self { files: 4, children: 2, upload: Duration::from_secs(300), queue: Duration::from_secs(15), wall: Duration::from_secs(40) }
    }
}

/// Why there is no text. [`Refusal::code`] is what the browser gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Not a PDF or DOCX file. An encrypted DOCX also looks like this.
    Format,
    /// A PNG or JPEG file: it needs OCR.
    Picture,
    /// No typed text, such as a scan: it needs OCR.
    NoTypedText,
    Password,
    TooManyPages,
    TextTooLong,
    /// The parser refused the file.
    Unreadable,
    /// The file needed more memory or processor time than one file can have.
    TooComplex,
    TimedOut,
    Busy,
    /// The fault is on this host, not in the file.
    Failed,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::Format => "format",
            Self::Picture => "picture",
            Self::NoTypedText => "no_typed_text",
            Self::Password => "password",
            Self::TooManyPages => "too_many_pages",
            Self::TextTooLong => "text_too_long",
            Self::Unreadable => "unreadable",
            Self::TooComplex => "too_complex",
            Self::TimedOut => "timed_out",
            Self::Busy => "busy",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageState {
    /// All text that was found is typed text from the file.
    Text,
    /// There is text, but some content was left out. The notes say what.
    Check,
    NotRead,
}

/// One page. A DOCX has no pages: all its text is page 1.
#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    pub number: usize,
    pub state: PageState,
    pub notes: Vec<String>,
    /// Markdown, with the notes as marks in front. The screen, the copy and the download use this
    /// one text, so a mark cannot be lost between them.
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Converted {
    /// `pdf` or `docx`.
    pub kind: String,
    /// False if any content was left out.
    pub complete: bool,
    /// The first lines of each copy and download.
    pub heading: String,
    pub pages: Vec<Page>,
}

/// Runs the children. The service has one, because it counts them.
pub struct Convert {
    /// The browser module of the workspace.
    pub module: ModuleFiles,
    program: PathBuf,
    limits: Limits,
    files: Semaphore,
    children: Semaphore,
}

/// The right to have one file on this host.
pub struct Place<'a> {
    _permit: SemaphorePermit<'a>,
}

impl Convert {
    /// This binary with the fixed limits. The link names the running program, also after an update
    /// replaced its file.
    pub fn current(module: ModuleFiles) -> Self {
        Self::new("/proc/self/exe".into(), Limits::default(), module)
    }

    /// `program` is an absolute path.
    pub fn new(program: PathBuf, limits: Limits, module: ModuleFiles) -> Self {
        let (files, children) = (Semaphore::new(limits.files), Semaphore::new(limits.children));
        Self { module, program, limits, files, children }
    }

    /// Take a place before the upload is read, so that waiting uploads use no memory.
    pub fn place(&self) -> Option<Place<'_>> {
        self.files.try_acquire().ok().map(|_permit| Place { _permit })
    }

    pub fn upload_limit(&self) -> Duration {
        self.limits.upload
    }

    /// Converts one file. To drop the future kills the child: a person who closes the page or
    /// cancels stops the work.
    pub async fn run(&self, _place: &Place<'_>, file: Bytes) -> Result<Converted, Refusal> {
        let Ok(Ok(_child)) = tokio::time::timeout(self.limits.queue, self.children.acquire()).await else {
            return Err(Refusal::Busy);
        };
        tokio::time::timeout(self.limits.wall, self.exchange(file)).await.unwrap_or(Err(Refusal::TimedOut))
    }

    async fn exchange(&self, file: Bytes) -> Result<Converted, Refusal> {
        let failed = |_| Refusal::Failed;
        let mut child = tokio::process::Command::new(&self.program)
            .arg(CHILD_ARG)
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // A panic message can quote the document.
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(failed)?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Refusal::Failed);
        };
        let send = async move {
            // A child that ends early closes the pipe; its answer or status says why.
            let _ = stdin.write_all(&file).await;
        };
        let mut answer = Vec::new();
        let mut stdout = stdout.take(MAX_ANSWER_BYTES + 1);
        let ((), read) = tokio::join!(send, stdout.read_to_end(&mut answer));
        read.map_err(failed)?;
        if answer.len() as u64 > MAX_ANSWER_BYTES {
            return Err(Refusal::TextTooLong);
        }
        let status = child.wait().await.map_err(failed)?;
        // A failed allocation aborts, a stack that cannot grow gives SEGV, the processor limit gives XCPU.
        if std::os::unix::process::ExitStatusExt::signal(&status).is_some() {
            return Err(Refusal::TooComplex);
        }
        if !status.success() {
            // The parser stopped with a panic, or the child could not set its limits.
            return Err(Refusal::Failed);
        }
        serde_json::from_slice::<Result<Converted, Refusal>>(&answer).map_err(|_| Refusal::Failed)?
    }
}

/// The private entry of the binary. It must run before the binary opens a file or starts a thread.
pub fn child_main() -> ExitCode {
    let answered = confine().and_then(|()| {
        let mut file = Vec::new();
        io::stdin().lock().read_to_end(&mut file)?;
        let answer = serde_json::to_vec(&convert(&file))?;
        let mut stdout = io::stdout().lock();
        stdout.write_all(&answer)?;
        stdout.flush()
    });
    if answered.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Sets the limits, soft and hard, before any input is read.
fn confine() -> io::Result<()> {
    // Rust opens each file with close-on-exec, but the service can itself have got a file without it.
    // Safe code cannot close such a file here, so the child does not run.
    let own = PathBuf::from(format!("/proc/{}/fd", std::process::id()));
    for entry in std::fs::read_dir(&own)? {
        let entry = entry?;
        let standard = ["0", "1", "2"].iter().any(|n| entry.file_name() == *n);
        // The listing itself is open during the loop.
        if !standard && std::fs::read_link(entry.path())? != own {
            return Err(io::Error::other("inherited descriptor"));
        }
    }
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

fn convert(file: &[u8]) -> Result<Converted, Refusal> {
    let kind = if file.starts_with(b"%PDF-") {
        Kind::Pdf
    } else if file.starts_with(b"PK\x03\x04") {
        Kind::Docx
    } else if file.starts_with(b"\x89PNG\r\n\x1a\n") || file.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err(Refusal::Picture);
    } else {
        return Err(Refusal::Format);
    };
    let options = Options { max_input_bytes: MAX_FILE_BYTES, max_pages: MAX_PAGES };
    let conversion = doc_convert::convert(file, Some(kind), &options).map_err(|error| match error {
        ConvertError::Unsupported { .. } => Refusal::NoTypedText,
        ConvertError::PasswordRequired => Refusal::Password,
        // The parent already refused a file that is too large.
        ConvertError::LimitExceeded { .. } => Refusal::TooManyPages,
        ConvertError::Malformed(_) | ConvertError::Engine(_) => Refusal::Unreadable,
    })?;
    let converted = present(conversion);
    let bytes: usize = converted.pages.iter().map(|page| page.text.len()).sum();
    if bytes > MAX_TEXT_BYTES { Err(Refusal::TextTooLong) } else { Ok(converted) }
}

/// The app's words for the facts that the engine reports.
fn present(conversion: Conversion) -> Converted {
    let docx = conversion.kind == Kind::Docx;
    let pages: Vec<Page> = conversion
        .pages
        .iter()
        .map(|page| {
            let number = page.index + 1;
            let markdown = page.markdown();
            let noted = || conversion.dropped.iter().filter(|note| note.page.is_none_or(|at| at == page.index));
            let (state, notes) = if markdown.is_empty() {
                // Never "blank": a scan also has no typed text.
                (PageState::NotRead, vec![format!("Page {number} was not read. It has no typed text, so it can be a scan.")])
            } else if noted().next().is_none() {
                (PageState::Text, vec![])
            } else if docx {
                (PageState::Check, noted().map(|note| format!("Compare with the original: {}.", note.message)).collect())
            } else {
                // The engine names a page with text only for its pictures.
                (PageState::Check, vec![format!("Page {number} has a picture that was not read. Compare with the original.")])
            };
            let marks = notes.iter().map(|note| format!("> **[{note}]**"));
            let text = marks.chain((!markdown.is_empty()).then_some(markdown)).collect::<Vec<_>>().join("\n\n");
            Page { number, state, notes, text }
        })
        .collect();
    let complete = pages.iter().all(|page| page.state == PageState::Text);
    Converted { kind: if docx { "docx" } else { "pdf" }.to_owned(), complete, heading: heading(&pages, complete), pages }
}

fn heading(pages: &[Page], complete: bool) -> String {
    const UNREDACTED: &str = "> **[This text is not redacted.]**";
    if complete {
        return UNREDACTED.to_owned();
    }
    let not_read: Vec<String> = pages.iter().filter(|page| page.state == PageState::NotRead).map(|page| page.number.to_string()).collect();
    let missing = if not_read.is_empty() {
        "Some content was left out. A mark shows each place.".to_owned()
    } else {
        format!("{} of {} pages were not read: {}.", not_read.len(), pages.len(), not_read.join(", "))
    };
    format!("> **[Incomplete. {missing}]**\n\n{UNREDACTED}")
}
