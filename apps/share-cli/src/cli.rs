//! The command line's behaviour (spec §9.2). Logic lives here, not in `main`, so tests run it in
//! process with their own streams and credential file.
//!
//! Exit codes: 0 success, 1 failure, 2 usage error. A usage error from the argument parser is
//! printed by `main`. Everything here reports failure as 1. No output ever contains the
//! enrolment code, a token or a key; the password appears only on the one `Password:` line of a
//! successful generated-password create.

use crate::args::{Command, Note, PasswordChoice, USAGE};
use linchpin_share_client::{Client, ClientError, CredentialFile};
use linchpin_share_workflow::manifest::{MAX_FILES, MAX_NOTE, MAX_TOTAL};
use linchpin_share_workflow::password;
use linchpin_share_workflow::workflow::{Options, SourceFile, Workflow};
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;

/// The streams and the credential file a command runs against.
pub struct Io<'a> {
    pub stdin: &'a mut dyn BufRead,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
    pub credentials: PathBuf,
}

/// Runs one command and returns the process exit code.
pub fn run(command: Command, io: &mut Io) -> i32 {
    match command {
        Command::Help => {
            let _ = io.stdout.write_all(USAGE.as_bytes());
            let _ = io.stdout.write_all(b"\n");
            0
        }
        Command::Enrol { server, code, device_name } => enrol(&server, &code, device_name.as_deref(), io),
        Command::Status => status(io),
        Command::Forget => forget(io),
        Command::List => list(io),
        Command::Delete { share_id } => delete(&share_id, io),
        Command::Create { note, files, expiry, read_once, password, yes } => create(&note, &files, expiry.seconds(), read_once, password, yes, io),
        Command::Open { link, out, password_prompt } => open(&link, &out, password_prompt, io),
        Command::Mcp { .. } => {
            let _ = io.stderr.write_all(b"share-cli mcp is started by main, not cli::run\n");
            1
        }
    }
}

fn client(io: &Io) -> Client {
    Client::new(CredentialFile::new(io.credentials.clone()))
}

fn fail(io: &mut Io, message: &str) -> i32 {
    let _ = writeln!(io.stderr, "{message}");
    1
}

/// One stdin line without its line ending.
fn read_line(io: &mut Io) -> Result<String, String> {
    let mut line = String::new();
    io.stdin.read_line(&mut line).map_err(|e| format!("could not read from standard input ({e})"))?;
    while line.ends_with(['\n', '\r']) {
        line.pop();
    }
    Ok(line)
}

fn enrol(server: &str, code: &str, device_name: Option<&str>, io: &mut Io) -> i32 {
    let code = if code == "-" {
        match read_line(io) {
            Ok(code) => code.trim().to_owned(),
            Err(message) => return fail(io, &message),
        }
    } else {
        code.to_owned()
    };
    let device_name = device_name.unwrap_or("share-cli");
    match client(io).enrol(server, &code, device_name) {
        Ok(status) => {
            let server = match status {
                linchpin_share_client::DeviceStatus::Enrolled { server, .. } => server,
                linchpin_share_client::DeviceStatus::NotEnrolled => return fail(io, "enrolment was not recorded"),
            };
            let _ = writeln!(io.stdout, "Enrolled with {server}.");
            0
        }
        Err(error) => fail(io, &error.to_string()),
    }
}

fn status(io: &mut Io) -> i32 {
    match client(io).status() {
        Ok(linchpin_share_client::DeviceStatus::Enrolled { server, device_id, .. }) => {
            let _ = writeln!(io.stdout, "Enrolled with {server} as device {device_id}.");
            0
        }
        Ok(linchpin_share_client::DeviceStatus::NotEnrolled) => {
            let _ = writeln!(io.stdout, "Not enrolled.");
            0
        }
        Err(error) => fail(io, &error.to_string()),
    }
}

fn forget(io: &mut Io) -> i32 {
    match client(io).forget_device() {
        Ok(()) => {
            let _ = writeln!(io.stdout, "Forgot this device.");
            0
        }
        Err(error) => fail(io, &error.to_string()),
    }
}

fn list(io: &mut Io) -> i32 {
    let shares = match client(io).list() {
        Ok(list) => list.shares,
        Err(error) => return fail(io, &error.to_string()),
    };
    if shares.is_empty() {
        let _ = writeln!(io.stdout, "No shares.");
        return 0;
    }
    for share in shares {
        let _ = writeln!(
            io.stdout,
            "{} state={:?} expires={} read-once={} password={} opens={}",
            share.share_id,
            share.state,
            share.expires_at,
            yes_no(share.read_once),
            yes_no(share.has_password),
            share.opens.len(),
        );
        for opened in &share.opens {
            let _ = writeln!(io.stdout, "  Opened at {} from {} (completed={})", opened.at, opened.ip, opened.completed);
        }
    }
    0
}

fn delete(share_id: &str, io: &mut Io) -> i32 {
    match client(io).delete(share_id) {
        Ok(()) => {
            let _ = writeln!(io.stdout, "Deleted share {share_id}.");
            0
        }
        Err(error) => fail(io, &error.to_string()),
    }
}

fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

/// The spec §9.4 warning shown whenever the sender turns the password off.
const NO_PASSWORD_WARNING: &str =
    "Without a password, email security scanners may open this message before your recipient, and your email provider can read it.";

fn create(note: &Note, files: &[PathBuf], expires_in_secs: u64, read_once: bool, password: PasswordChoice, yes: bool, io: &mut Io) -> i32 {
    if password == PasswordChoice::None {
        let _ = writeln!(io.stderr, "{NO_PASSWORD_WARNING}");
    }
    let mut workflow = Workflow::new();
    if let Err(message) = compose(&mut workflow, note, files) {
        return fail(io, &message);
    }
    let shown_password = match prepare_password(password, io) {
        Ok(shown) => shown,
        Err(message) => return fail(io, &message),
    };
    let password = match shown_password.as_deref() {
        Some(text) => match linchpin_share_workflow::keys::Password::new(text) {
            Ok(password) => Some(password),
            Err(error) => return fail(io, &error.to_string()),
        },
        None => None,
    };
    if let Err(message) = workflow.set_options(Options { expires_in_secs, read_once, password }).map_err(workflow_error) {
        return fail(io, &message);
    }
    if let Err(message) = review(&mut workflow, io) {
        return fail(io, &message);
    }
    if !yes && !confirm(io) {
        return fail(io, "Cancelled. Nothing was uploaded.");
    }
    upload(&mut workflow, shown_password.as_deref(), io)
}

/// Reads the note and the files into the composing workflow.
fn compose(workflow: &mut Workflow, note: &Note, files: &[PathBuf]) -> Result<(), String> {
    if files.len() > MAX_FILES {
        return Err("more than 20 files".into());
    }
    match note {
        Note::Text(text) => workflow.set_note(text.clone()).map_err(workflow_error)?,
        Note::File(path) => {
            let bytes = read_bounded(path, MAX_NOTE as u64)?;
            let text = String::from_utf8(bytes).map_err(|_| "the note file must contain UTF-8 text")?;
            workflow.set_note(text).map_err(workflow_error)?;
        }
        Note::None => {}
    }
    let mut remaining = MAX_TOTAL;
    for path in files {
        let name = path.file_name().ok_or_else(|| format!("a file path needs a file name: {}", path.display()))?.to_string_lossy().into_owned();
        let bytes = read_bounded(path, remaining)?;
        remaining -= bytes.len() as u64;
        workflow.add_file(SourceFile { name, media_type: "application/octet-stream".into(), bytes }).map_err(workflow_error)?;
    }
    Ok(())
}

fn read_bounded(path: &std::path::Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|_| "the input file could not be opened")?;
    let metadata = file.metadata().map_err(|_| "the input file could not be inspected")?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err("the input is not a regular file within the share size limit".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| "the input file could not be read")?;
    if bytes.len() as u64 > limit {
        return Err("the input file grew beyond the share size limit".into());
    }
    Ok(bytes)
}

fn workflow_error(error: linchpin_share_workflow::Error) -> String {
    error.to_string()
}

/// The generated password to show after upload, if one is generated. The prompt and the §9.4
/// warning happen here, before the review summary.
fn prepare_password(password: PasswordChoice, io: &mut Io) -> Result<Option<String>, String> {
    match password {
        PasswordChoice::Generate => {
            let mut rng = linchpin_share_workflow::os_random;
            let generated = password::generate(&mut rng).map_err(|e| e.to_string())?;
            Ok(Some(generated.expose().to_owned()))
        }
        PasswordChoice::Prompt => {
            let _ = writeln!(io.stderr, "The password input is echoed: anyone watching the screen sees it.");
            let first = read_line(io)?;
            let second = read_line(io)?;
            if first.is_empty() {
                return Err("the password must not be empty".into());
            }
            if first != second {
                return Err("the two passwords do not match".into());
            }
            Ok(Some(first))
        }
        PasswordChoice::None => Ok(None),
    }
}

/// The review summary on stderr: names, sizes, digests and the options.
fn review(workflow: &mut Workflow, io: &mut Io) -> Result<(), String> {
    let review = workflow.review(MAX_TOTAL).map_err(workflow_error)?;
    let _ = writeln!(io.stderr, "Review ({} file(s)):", review.manifest.files.len());
    for file in &review.manifest.files {
        let _ = writeln!(io.stderr, "  {} {} bytes sha256:{}", file.name, file.size, file.sha256);
    }
    let _ = writeln!(
        io.stderr,
        "  note: {} characters\n  expiry: {} seconds\n  read-once: {}\n  password: {}",
        review.manifest.note.len(),
        review.expires_in_secs,
        yes_no(review.read_once),
        yes_no(review.has_password),
    );
    let _ = writeln!(io.stderr, "Note:\n{}", review.manifest.note);
    Ok(())
}

fn confirm(io: &mut Io) -> bool {
    let _ = io.stderr.write_all(b"Upload? [y/N] ");
    let _ = io.stderr.flush();
    match read_line(io) {
        Ok(answer) => answer.trim().eq_ignore_ascii_case("y") || answer.trim().eq_ignore_ascii_case("yes"),
        Err(_) => false,
    }
}

fn upload(workflow: &mut Workflow, shown_password: Option<&str>, io: &mut Io) -> i32 {
    let mut rng = linchpin_share_workflow::os_random;
    match client(io).upload(workflow, &mut rng) {
        Ok(shared) => {
            let mut out = String::new();
            out.push_str(&format!("Link: {}\n", shared.link()));
            if let Some(password) = shown_password {
                out.push_str(&format!("Password: {password}\n"));
            }
            if io.stdout.write_all(out.as_bytes()).is_err() {
                return fail(io, "the link could not be written to standard output; it is lost");
            }
            let _ = writeln!(io.stderr, "For the most privacy, send the password by text or phone.");
            0
        }
        Err(error) => fail(io, &format!("{error}\nUpload was not confirmed. Check your share list before creating another share.")),
    }
}

/// The recipient's open (spec §9.2): claim, decrypt, verify, then write into the output folder.
fn open(link: &str, out: &std::path::Path, password_prompt: bool, io: &mut Io) -> i32 {
    let link = if link == "-" {
        match read_line(io) {
            Ok(line) => line.trim().to_owned(),
            Err(message) => return fail(io, &message),
        }
    } else {
        link.to_owned()
    };
    let password = match password_text(password_prompt, io) {
        Ok(password) => password,
        Err(message) => return fail(io, &message),
    };
    match linchpin_share_client::share::open(&link, password.as_ref(), out) {
        Ok(opened) => {
            let _ = writeln!(io.stdout, "{}", opened.note);
            for path in &opened.files {
                let _ = writeln!(io.stderr, "Saved: {}", path.display());
            }
            if !opened.completed {
                let _ = writeln!(io.stderr, "The server was not told the message was opened; it stays until it expires or is opened again.");
            }
            0
        }
        Err(ClientError::PasswordRequired) => fail(io, "This message needs a password. Run again with --password-prompt."),
        Err(error) => fail(io, &error.to_string()),
    }
}

fn password_text(password_prompt: bool, io: &mut Io) -> Result<Option<linchpin_share_workflow::keys::Password>, String> {
    if !password_prompt {
        return Ok(None);
    }
    let text = read_line(io)?;
    if text.is_empty() {
        return Err("the password must not be empty".into());
    }
    linchpin_share_workflow::keys::Password::new(&text).map(Some).map_err(|e| e.to_string())
}
