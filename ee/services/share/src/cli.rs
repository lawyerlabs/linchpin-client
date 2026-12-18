//! `share-server admin` (spec §6.10, §6.11): headless commands that the firm admin runs on the
//! server host. They work directly on the database, also while the service runs, and never touch
//! ciphertext.

use crate::ApiError;
use crate::store::{DeviceInfo, EventRow, LIMIT_NAMES, Store};
use linchpin_share_workflow::wire::{ErrorCode, Timestamp};
use serde_json::{Value, json};
use std::io::Write;
use std::path::PathBuf;
use zeroize::{Zeroize, Zeroizing};

pub const ADMIN_USAGE: &str = "usage: share-server admin --db FILE COMMAND
commands:
  sender add --name NAME --email EMAIL      add a sender; prints the sender ID
  sender list [--after SENDER_ID]           list a page of senders as JSON
  sender disable SENDER_ID                  stop every device of a sender at once
  sender enable SENDER_ID                   re-enable a previously disabled sender
  enrol --sender SENDER_ID [--secret-fd FD] print a single-use enrolment code (15 minutes);
                                            FD (3 or greater) supplies the delegated credential
  devices [--sender SENDER_ID]              list devices, one JSON object per line
  revoke-device DEVICE_ID                   revoke a device for good
  events [--since TIME] [--sender SENDER_ID] [--format jsonl|csv]
                                            export the audit; TIME is like 2026-12-13T10:00:00Z
  retention show                            print the audit retention in days
  retention set DAYS                        keep audit rows this many days (1 to 36500)
  limits show                               print the changeable limits, one per line
  limits set NAME VALUE                     change a limit (applies within a minute)
  plan provision DEPLOYMENT_ID              initialize a new deployment as Free
  plan usage CONFIG_FILE                    report service-owned usage as JSON
  management bind --share-installation ID --auth-installation ID
                                            bind once to this Auth installation";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Jsonl,
    Csv,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminCommand {
    Help,
    SenderAdd { name: String, email: String },
    SenderList { after: Option<String> },
    SenderDisable { sender: String },
    SenderEnable { sender: String },
    // `secret_fd` is the inherited pipe that receives the enrolment code (share-admin-proposed
    // §CLI). Only its number is kept on the command.
    Enrol { sender: String, secret_fd: Option<i32> },
    Devices { sender: Option<String> },
    RevokeDevice { device: String },
    Events { since: Option<i64>, sender: Option<String>, format: Format },
    RetentionShow,
    RetentionSet { days: u32 },
    LimitsShow,
    PlanProvision { deployment_id: String },
    PlanUsage { config: PathBuf },
    ManagementBind { product: String, auth: String },
    LimitsSet { name: String, value: u64 },
}

/// Named options after a command, each at most once and each with a value.
fn options<'a>(args: &'a [String], allowed: &[&str]) -> Result<Vec<(&'a str, &'a str)>, String> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(format!("unknown option {flag}\n{ADMIN_USAGE}"));
        }
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        if out.iter().any(|(f, _)| f == flag) {
            return Err(format!("{flag} is given twice"));
        }
        out.push((flag, value));
    }
    Ok(out)
}

fn take(opts: &[(&str, &str)], flag: &str) -> Option<String> {
    opts.iter().find(|(f, _)| *f == flag).map(|(_, v)| (*v).to_owned())
}

fn one(args: &[String], what: &str) -> Result<String, String> {
    match args {
        [value] if !value.starts_with("--") => Ok(value.clone()),
        _ => Err(format!("expected one {what}\n{ADMIN_USAGE}")),
    }
}

/// Parses the `--secret-fd` value: a descriptor number of 3 or greater. 0, 1 and 2 are the
/// standard streams, which the contract refuses.
fn parse_secret_fd(value: &str) -> Result<i32, String> {
    let fd = value.parse::<i32>().map_err(|_| "FD must be a whole number".to_string())?;
    if fd < 3 {
        return Err("FD must be 3 or greater (0, 1 and 2 are the standard streams)".to_string());
    }
    Ok(fd)
}

/// Parses everything after `admin`: `--db FILE` and a command.
pub fn parse_admin(args: &[String]) -> Result<(Option<PathBuf>, AdminCommand), String> {
    if matches!(args, [] | [_]) || args.first().is_some_and(|a| a == "--help") {
        return if args.first().is_some_and(|a| a == "--help") { Ok((None, AdminCommand::Help)) } else { Err(ADMIN_USAGE.into()) };
    }
    let (db, rest) = match args {
        [flag, db, rest @ ..] if flag == "--db" => (PathBuf::from(db), rest),
        _ => return Err(format!("--db FILE comes first\n{ADMIN_USAGE}")),
    };
    let words: Vec<&str> = rest.iter().take(2).map(String::as_str).collect();
    let command = match words.as_slice() {
        ["sender", "add", ..] => {
            let opts = options(&rest[2..], &["--name", "--email"])?;
            AdminCommand::SenderAdd {
                name: take(&opts, "--name").ok_or("--name is required")?,
                email: take(&opts, "--email").ok_or("--email is required")?,
            }
        }
        ["sender", "list", ..] => AdminCommand::SenderList { after: take(&options(&rest[2..], &["--after"])?, "--after") },
        ["sender", "disable", ..] => AdminCommand::SenderDisable { sender: one(&rest[2..], "sender ID")? },
        ["sender", "enable", ..] => AdminCommand::SenderEnable { sender: one(&rest[2..], "sender ID")? },
        ["enrol", ..] => {
            let opts = options(&rest[1..], &["--sender", "--secret-fd"])?;
            let secret_fd = match take(&opts, "--secret-fd") {
                Some(value) => Some(parse_secret_fd(&value)?),
                None => return Err(format!("--secret-fd is required for enrol\n{ADMIN_USAGE}")),
            };
            AdminCommand::Enrol { sender: take(&opts, "--sender").ok_or("--sender is required")?, secret_fd }
        }
        ["devices", ..] => AdminCommand::Devices { sender: take(&options(&rest[1..], &["--sender"])?, "--sender") },
        ["revoke-device", ..] => AdminCommand::RevokeDevice { device: one(&rest[1..], "device ID")? },
        ["events", ..] => {
            let opts = options(&rest[1..], &["--since", "--sender", "--format"])?;
            let since = take(&opts, "--since")
                .map(|t| Timestamp::parse(&t).map(Timestamp::unix).map_err(|_| "--since must be a time like 2026-12-13T10:00:00Z".to_string()))
                .transpose()?;
            let format = match take(&opts, "--format").as_deref() {
                None | Some("jsonl") => Format::Jsonl,
                Some("csv") => Format::Csv,
                Some(_) => return Err("--format is jsonl or csv".into()),
            };
            AdminCommand::Events { since, sender: take(&opts, "--sender"), format }
        }
        ["retention", "show"] if rest.len() == 2 => AdminCommand::RetentionShow,
        ["retention", "set", ..] => {
            let days = one(&rest[2..], "number of days")?.parse::<u32>().map_err(|_| "DAYS must be a whole number".to_string())?;
            AdminCommand::RetentionSet { days }
        }
        ["plan", "provision", ..] => AdminCommand::PlanProvision { deployment_id: one(&rest[2..], "deployment ID")? },
        ["plan", "usage", ..] => AdminCommand::PlanUsage { config: PathBuf::from(one(&rest[2..], "plan configuration file")?) },
        ["management", "bind", ..] => {
            let opts = options(&rest[2..], &["--share-installation", "--auth-installation"])?;
            AdminCommand::ManagementBind {
                product: take(&opts, "--share-installation").ok_or("--share-installation is required")?,
                auth: take(&opts, "--auth-installation").ok_or("--auth-installation is required")?,
            }
        }
        ["limits", "show"] if rest.len() == 2 => AdminCommand::LimitsShow,
        ["limits", "set", ..] => {
            let (name, value) = match &rest[2..] {
                [name, value] if !name.starts_with("--") => (name.as_str(), value.as_str()),
                _ => return Err(format!("expected NAME VALUE\n{ADMIN_USAGE}")),
            };
            let value = value.parse::<u64>().map_err(|_| "VALUE must be a whole number".to_string())?;
            AdminCommand::LimitsSet { name: name.to_owned(), value }
        }
        _ => return Err(format!("unknown command\n{ADMIN_USAGE}")),
    };
    Ok((Some(db), command))
}

fn time(secs: i64) -> Value {
    Timestamp::from_unix(secs).map_or(Value::Null, |t| Value::String(t.to_string()))
}

fn device_json(d: &DeviceInfo) -> Value {
    json!({
        "device_id": d.id,
        "sender_id": d.sender_id,
        "name": d.name,
        "created_at": time(d.created_at),
        "revoked_at": d.revoked_at.map_or(Value::Null, time),
        "revoke_reason": d.revoke_reason,
    })
}

fn event_json(e: &EventRow) -> Value {
    json!({
        "id": e.id,
        "at": time(e.at),
        "kind": e.kind,
        "sender_id": e.sender_id,
        "device_id": e.device_id,
        "share_id": e.share_id,
        "client_ip": e.client_ip,
        "detail": serde_json::from_str::<Value>(&e.detail_json).unwrap_or_else(|_| Value::String(e.detail_json.clone())),
    })
}

/// One CSV field: quoted when needed, and with a leading `'` where a spreadsheet would read a
/// formula.
fn csv_field(text: &str) -> String {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_owned() };
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

fn event_csv(e: &EventRow) -> String {
    let at = Timestamp::from_unix(e.at).map(|t| t.to_string()).unwrap_or_default();
    let opt = |v: &Option<String>| v.clone().unwrap_or_default();
    [e.id.to_string(), at, e.kind.clone(), opt(&e.sender_id), opt(&e.device_id), opt(&e.share_id), opt(&e.client_ip), e.detail_json.clone()]
        .iter()
        .map(|f| csv_field(f))
        .collect::<Vec<_>>()
        .join(",")
}

/// Why an audit export stopped: the database, or the output.
enum ExportError {
    Store(ApiError),
    Write(String),
}

impl From<ApiError> for ExportError {
    fn from(e: ApiError) -> Self {
        Self::Store(e)
    }
}

fn failed(code: ErrorCode) -> String {
    match code {
        ErrorCode::NotAvailable => "not found".into(),
        ErrorCode::InvalidRequest => "invalid value".into(),
        _ => "the database could not be read or written".into(),
    }
}

/// Checks the inherited descriptor is a pipe and not read-only, then opens it for writing.
/// Sockets and regular files are refused. Runs before any code row is created, so a refused
/// descriptor leaves no row. Errors are fixed text.
#[cfg(target_os = "linux")]
fn open_secret_pipe(fd: i32) -> Result<std::fs::File, String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    if fd < 3 {
        return Err("FD must be 3 or greater (0, 1 and 2 are the standard streams)".to_string());
    }
    let link = PathBuf::from(format!("/proc/self/fd/{fd}"));
    let target = std::fs::read_link(&link).map_err(|_| "the secret descriptor is not open".to_string())?;
    if !secret_target_is_pipe(&target) {
        return Err("the secret descriptor must be a pipe".to_string());
    }
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).map_err(|_| "the secret descriptor is not open".to_string())?;
    if !fdinfo_allows_write(&info) {
        return Err("the secret descriptor is not open for writing".to_string());
    }
    // Opening a FIFO for writing blocks until a reader exists. O_NONBLOCK makes a reader-less
    // pipe fail fast instead of hanging the admin command.
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(&link)
        .map_err(|_| "the secret descriptor is not open for writing".to_string())
}

/// Linux `O_NONBLOCK` (`0o4000` on the architectures this service targets).
#[cfg(target_os = "linux")]
const O_NONBLOCK: i32 = 0o4000;

/// A pipe's `/proc/self/fd` link reads `pipe:[inode]`. Sockets read `socket:[...]` and files
/// read a path, so neither matches.
#[cfg(target_os = "linux")]
fn secret_target_is_pipe(target: &std::path::Path) -> bool {
    target.to_str().is_some_and(|t| t.starts_with("pipe:["))
}

/// `/proc/self/fdinfo/N` gives `flags:` in octal. The low two bits are the access mode: 0 is
/// read-only, 1 write-only and 2 read-write. Only read-only is refused.
#[cfg(target_os = "linux")]
fn fdinfo_allows_write(info: &str) -> bool {
    info.lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
        .is_some_and(|flags| flags & 0o3 != 0)
}

#[cfg(not(target_os = "linux"))]
fn open_secret_pipe(fd: i32) -> Result<std::fs::File, String> {
    if fd < 3 {
        return Err("FD must be 3 or greater (0, 1 and 2 are the standard streams)".to_string());
    }
    Err("--secret-fd needs Linux descriptor support".to_string())
}

/// Writes the code to the secret pipe after commit. A failure here has an unknown outcome for
/// the caller, so it returns the fixed `result_withheld` error. The caller never retries.
fn deliver_code(pipe: &mut impl Write, payload: &[u8]) -> Result<(), String> {
    pipe.write_all(payload).and_then(|_| pipe.flush()).map_err(|_| "result_withheld".to_string())
}

/// Runs one admin command and writes its result to `out`.
pub fn run_admin(store: &Store, command: &AdminCommand, out: &mut dyn Write) -> Result<(), String> {
    let io = |e: std::io::Error| format!("cannot write output: {}", e.kind());
    match command {
        AdminCommand::Help => writeln!(out, "{ADMIN_USAGE}").map_err(io),
        AdminCommand::SenderAdd { name, email } => {
            let id = store.add_sender(name, email).map_err(|e| failed(e.0))?;
            writeln!(out, "{id}").map_err(io)
        }
        AdminCommand::SenderList { after } => {
            let page = store.senders(after.as_deref()).map_err(|e| failed(e.0))?;
            let json = serde_json::to_string(&page).map_err(|_| "cannot encode the sender page")?;
            writeln!(out, "{json}").map_err(io)
        }
        AdminCommand::SenderDisable { sender } => {
            store.disable_sender(sender).map_err(|e| failed(e.0))?;
            writeln!(out, "disabled {sender}").map_err(io)
        }
        AdminCommand::SenderEnable { sender } => {
            store.enable_sender(sender).map_err(|e| failed(e.0))?;
            writeln!(out, "enabled {sender}").map_err(io)
        }
        AdminCommand::Enrol { sender, secret_fd } => {
            // Contract: the code goes only to the inherited pipe, never to stdout. The pipe is
            // opened and checked before the code row is created, so a refused descriptor leaves
            // no row. On a write failure after commit the outcome is unknown: return the fixed
            // `result_withheld` error and do not retry; the operator reissues.
            let mut pipe = match secret_fd {
                Some(fd) => open_secret_pipe(*fd)?,
                None => return Err("--secret-fd is required for enrol".into()),
            };
            let code = store.create_enrol_code(sender).map_err(|e| failed(e.0))?;
            let mut payload = Zeroizing::new(format!("{}\n", code.code));
            deliver_code(&mut pipe, payload.as_bytes())?;
            let expires = Timestamp::from_unix(code.expires_at).map(|t| t.to_string()).unwrap_or_default();
            drop(pipe); // close the descriptor before reporting
            payload.zeroize();
            // The code is committed and delivered; a failed confirmation is still an unknown outcome.
            writeln!(out, "issued {sender}\nexpires {expires}").and_then(|_| out.flush()).map_err(|_| "result_withheld".to_string())
        }
        AdminCommand::Devices { sender } => {
            for device in store.devices(sender.as_deref()).map_err(|e| failed(e.0))? {
                writeln!(out, "{}", device_json(&device)).map_err(io)?;
            }
            Ok(())
        }
        AdminCommand::RevokeDevice { device } => {
            store.revoke_device(device).map_err(|e| failed(e.0))?;
            writeln!(out, "revoked {device}").map_err(io)
        }
        AdminCommand::Events { since, sender, format } => {
            // Rows are written as they are read, so a large audit never sits in memory.
            let mut out = std::io::BufWriter::new(out);
            if *format == Format::Csv {
                writeln!(out, "id,at,kind,sender_id,device_id,share_id,client_ip,detail").map_err(io)?;
            }
            store
                .for_each_event(*since, sender.as_deref(), |event| {
                    match format {
                        Format::Jsonl => writeln!(out, "{}", event_json(event)),
                        Format::Csv => writeln!(out, "{}", event_csv(event)),
                    }
                    .map_err(|e| ExportError::Write(io(e)))
                })
                .map_err(|e| match e {
                    ExportError::Store(e) => failed(e.0),
                    ExportError::Write(message) => message,
                })?;
            out.flush().map_err(io)
        }
        AdminCommand::RetentionShow => {
            let days = store.retention_days().map_err(|e| failed(e.0))?;
            writeln!(out, "retention {days} days").map_err(io)
        }
        AdminCommand::RetentionSet { days } => {
            store.set_retention_days(*days).map_err(|e| failed(e.0))?;
            writeln!(out, "retention {days} days").map_err(io)
        }
        AdminCommand::PlanProvision { deployment_id } => {
            store.provision_free_plan(deployment_id).map_err(|e| match e.0 {
                ErrorCode::Conflict => "the deployment is already bound or needs an accounting migration".into(),
                code => failed(code),
            })?;
            writeln!(out, "Plan provisioned").map_err(io)
        }
        AdminCommand::PlanUsage { config } => {
            let status = crate::config::bind_plan(store.clone(), config)?.plan_usage().map_err(|_| "plan usage is unavailable")?;
            let value = serde_json::to_string(&status).map_err(|_| "cannot encode plan usage")?;
            writeln!(out, "{value}").map_err(io)
        }
        AdminCommand::ManagementBind { product, auth } => {
            store.provision_management_binding(product, auth, "firm").map_err(|e| match e.0 {
                ErrorCode::Conflict => "management binding differs or needs reconciliation".to_owned(),
                code => failed(code),
            })?;
            writeln!(out, "Management binding verified").map_err(io)
        }
        AdminCommand::LimitsShow => {
            let limits = store.effective_limits().map_err(|e| failed(e.0))?;
            for name in LIMIT_NAMES {
                let value = limits.value(name).unwrap_or_default();
                writeln!(out, "{name} {value}").map_err(io)?;
            }
            Ok(())
        }
        AdminCommand::LimitsSet { name, value } => {
            store.set_limit(name, *value).map_err(|e| failed(e.0))?;
            writeln!(out, "{name} {value}\ntakes effect within a minute").map_err(io)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    type Test = Result<(), Box<dyn std::error::Error>>;

    fn parse(words: &[&str]) -> Result<(Option<PathBuf>, AdminCommand), String> {
        parse_admin(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn secret_fd_is_accepted_for_enrol_only() -> Test {
        assert_eq!(
            parse(&["--db", "d.sqlite", "enrol", "--sender", "snd_1", "--secret-fd", "7"])?.1,
            AdminCommand::Enrol { sender: "snd_1".into(), secret_fd: Some(7) }
        );
        // No other command accepts it, and enrol refuses to run without it.
        assert!(parse(&["--db", "d.sqlite", "devices", "--secret-fd", "7"]).is_err());
        assert!(parse(&["--db", "d.sqlite", "enrol", "--sender", "snd_1"]).is_err());
        assert!(parse(&["--db", "d.sqlite", "enrol", "--sender", "snd_1", "--secret-fd"]).is_err());
        Ok(())
    }

    #[test]
    fn secret_fd_rejects_descriptors_it_cannot_use() {
        for bad in ["", "x", "1.5", "-1", "0", "1", "2", "999999999999"] {
            assert!(parse_secret_fd(bad).is_err(), "{bad:?} must be refused");
        }
        for good in ["3", "4", "255"] {
            assert!(parse_secret_fd(good).is_ok(), "{good:?} must be accepted");
        }
    }

    #[test]
    fn direct_secret_fd_opening_rejects_standard_streams() -> Test {
        assert!(open_secret_pipe(0).is_err());
        assert!(open_secret_pipe(1).is_err());
        assert!(open_secret_pipe(2).is_err());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn secret_target_must_read_as_a_pipe() {
        assert!(secret_target_is_pipe(std::path::Path::new("pipe:[12345]")));
        assert!(!secret_target_is_pipe(std::path::Path::new("socket:[12345]")));
        assert!(!secret_target_is_pipe(std::path::Path::new("/tmp/secret.txt")));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn fdinfo_refuses_read_only_descriptors() {
        // Access mode is the low two bits of the octal flags: 0 read-only, 1 write-only, 2 read-write.
        assert!(!fdinfo_allows_write("pos:\t0\nflags:\t0100000\nmnt_id:\t14\n"));
        assert!(fdinfo_allows_write("pos:\t0\nflags:\t0100001\nmnt_id:\t14\n"));
        assert!(fdinfo_allows_write("pos:\t0\nflags:\t0100002\nmnt_id:\t14\n"));
        assert!(!fdinfo_allows_write("no flags line here"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn secret_descriptor_must_be_a_writable_pipe() -> Test {
        // A regular file is refused, as are unopened descriptors.
        let file = tempfile::NamedTempFile::new()?;
        assert!(open_secret_pipe(file.as_raw_fd()).is_err());
        assert!(open_secret_pipe(9999).is_err());
        Ok(())
    }

    #[test]
    fn a_failed_code_write_is_result_withheld() -> Test {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(deliver_code(&mut Broken, b"code\n").err().as_deref(), Some("result_withheld"));
        assert!(deliver_code(&mut Vec::new(), b"code\n").is_ok());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn secret_pipe_without_a_reader_returns_and_fails_the_write() -> Test {
        // The reopen must return without waiting for a reader. The write then fails, so the
        // caller reports `result_withheld`.
        let (read, write) = std::io::pipe()?;
        drop(read);
        let mut reopened = open_secret_pipe(write.as_raw_fd())?;
        assert_eq!(deliver_code(&mut reopened, b"code\n").err().as_deref(), Some("result_withheld"));
        Ok(())
    }
}
