//! Command-line argument parsing for `share-cli`.
//!
//! Parsing only: no file access and no network. The commands follow
//! `linchpin/docs/secure-share-spec.md` §9.2 (CLI) and §9.3 (MCP, including
//! the rule that `mcp` refuses to start without both automation roots); the
//! password default follows §9.4 (a password is generated unless the sender
//! chooses otherwise). Errors name the offending option and never repeat
//! secret values such as the enrolment code, the note text or an `open` link.

/// How long a share lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    Hour,
    Day,
    Week,
    Month,
}

impl Expiry {
    /// "1h", "1d", "7d" or "30d".
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "1h" => Some(Expiry::Hour),
            "1d" => Some(Expiry::Day),
            "7d" => Some(Expiry::Week),
            "30d" => Some(Expiry::Month),
            _ => None,
        }
    }

    /// 3600, 86400, 604800 or 2592000.
    pub fn seconds(self) -> u64 {
        match self {
            Expiry::Hour => 3600,
            Expiry::Day => 86400,
            Expiry::Week => 604800,
            Expiry::Month => 2592000,
        }
    }
}

/// The note attached to a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    None,
    Text(String),
    File(std::path::PathBuf),
}

/// What `share-cli` should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Enrol { server: String, code: String, device_name: Option<String> },
    Status,
    Forget,
    Create { note: Note, files: Vec<std::path::PathBuf>, expiry: Expiry, read_once: bool, password: PasswordChoice, yes: bool },
    List,
    Delete { share_id: String },
    Open { link: String, out: std::path::PathBuf, password_prompt: bool },
    Mcp { read_root: std::path::PathBuf, write_root: std::path::PathBuf },
}

/// How the share password is chosen; generated unless the sender chooses
/// otherwise (spec §9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordChoice {
    Generate,
    Prompt,
    None,
}

/// The usage text printed for `--help` and after a usage error.
pub const USAGE: &str = "Share files securely.

Usage:
  share-cli help
  share-cli enrol --server URL --code CODE|- [--name NAME]
  share-cli status
  share-cli forget
  share-cli create [--note TEXT | --note-file PATH] [--file PATH]... [--expires 1h|1d|7d|30d] [--read-once | --reusable] [--password-prompt | --no-password] [--yes]
  share-cli list
  share-cli delete SHARE_ID
  share-cli open LINK|- --out DIR [--password-prompt]
  share-cli mcp --automation-read-root DIR --automation-write-root DIR (deferred; optional build feature)

A '-' in place of CODE or LINK reads it from standard input, so it does not
appear in the process list.";

/// Parses the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(first) = args.first() else {
        return Ok(Command::Help);
    };
    if matches!(first.as_str(), "--help" | "-h" | "help") {
        return Ok(Command::Help);
    }
    let rest = &args[1..];
    match first.as_str() {
        "enrol" => parse_enrol(rest),
        "status" => parse_bare(rest, Command::Status, "status"),
        "forget" => parse_bare(rest, Command::Forget, "forget"),
        "list" => parse_bare(rest, Command::List, "list"),
        "create" => parse_create(rest),
        "delete" => parse_delete(rest),
        "open" => parse_open(rest),
        "mcp" => parse_mcp(rest),
        other => Err(unknown_command(other)),
    }
}

fn parse_enrol(words: &[String]) -> Result<Command, String> {
    let mut server = None;
    let mut code = None;
    let mut device_name = None;
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        if word.starts_with('-') {
            match word {
                "--server" => {
                    reject_repeat(server.is_some(), "--server")?;
                    server = Some(option_value("--server", words, index)?.to_string());
                    index += 2;
                }
                "--code" => {
                    reject_repeat(code.is_some(), "--code")?;
                    code = Some(option_value("--code", words, index)?.to_string());
                    index += 2;
                }
                "--name" => {
                    reject_repeat(device_name.is_some(), "--name")?;
                    device_name = Some(option_value("--name", words, index)?.to_string());
                    index += 2;
                }
                other => return Err(unknown_option(other)),
            }
        } else {
            return Err(unexpected_argument("enrol"));
        }
    }
    let Some(server) = server else {
        return Err(usage_error("enrol requires --server"));
    };
    let Some(code) = code else {
        return Err(usage_error("enrol requires --code"));
    };
    Ok(Command::Enrol { server, code, device_name })
}

fn parse_bare(words: &[String], command: Command, name: &str) -> Result<Command, String> {
    match words.first() {
        Some(word) if word.starts_with('-') => Err(unknown_option(word)),
        Some(_) => Err(unexpected_argument(name)),
        None => Ok(command),
    }
}

fn parse_create(words: &[String]) -> Result<Command, String> {
    let mut note = None;
    let mut note_file = None;
    let mut files: Vec<String> = Vec::new();
    let mut expiry = None;
    let mut read_once_flag = false;
    let mut reusable = false;
    let mut password_prompt = false;
    let mut no_password = false;
    let mut yes = false;
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        if word.starts_with('-') {
            match word {
                "--note" => {
                    reject_repeat(note.is_some(), "--note")?;
                    note = Some(option_value("--note", words, index)?.to_string());
                    index += 2;
                }
                "--note-file" => {
                    reject_repeat(note_file.is_some(), "--note-file")?;
                    note_file = Some(option_value("--note-file", words, index)?.to_string());
                    index += 2;
                }
                "--file" => {
                    files.push(option_value("--file", words, index)?.to_string());
                    index += 2;
                }
                "--expires" => {
                    reject_repeat(expiry.is_some(), "--expires")?;
                    let raw = option_value("--expires", words, index)?;
                    let parsed = Expiry::parse(raw)
                        .ok_or_else(|| usage_error(&format!("invalid value for --expires: '{raw}' (expected 1h, 1d, 7d or 30d)")))?;
                    expiry = Some(parsed);
                    index += 2;
                }
                "--read-once" => {
                    reject_repeat(read_once_flag, "--read-once")?;
                    read_once_flag = true;
                    index += 1;
                }
                "--reusable" => {
                    reject_repeat(reusable, "--reusable")?;
                    reusable = true;
                    index += 1;
                }
                "--password-prompt" => {
                    reject_repeat(password_prompt, "--password-prompt")?;
                    password_prompt = true;
                    index += 1;
                }
                "--no-password" => {
                    reject_repeat(no_password, "--no-password")?;
                    no_password = true;
                    index += 1;
                }
                "--yes" => {
                    reject_repeat(yes, "--yes")?;
                    yes = true;
                    index += 1;
                }
                other => return Err(unknown_option(other)),
            }
        } else {
            return Err(unexpected_argument("create"));
        }
    }
    if note.is_some() && note_file.is_some() {
        return Err(usage_error("options --note and --note-file cannot be combined"));
    }
    if read_once_flag && reusable {
        return Err(usage_error("options --read-once and --reusable cannot be combined"));
    }
    if password_prompt && no_password {
        return Err(usage_error("options --password-prompt and --no-password cannot be combined"));
    }
    if note.is_none() && note_file.is_none() && files.is_empty() {
        return Err(usage_error("create needs a note (--note or --note-file) or at least one --file"));
    }
    let note = match (note, note_file) {
        (Some(text), _) => Note::Text(text),
        (None, Some(path)) => Note::File(std::path::PathBuf::from(path)),
        (None, None) => Note::None,
    };
    let password = if password_prompt {
        PasswordChoice::Prompt
    } else if no_password {
        PasswordChoice::None
    } else {
        PasswordChoice::Generate
    };
    Ok(Command::Create {
        note,
        files: files.into_iter().map(std::path::PathBuf::from).collect(),
        expiry: expiry.unwrap_or(Expiry::Week),
        read_once: !reusable,
        password,
        yes,
    })
}

fn parse_delete(words: &[String]) -> Result<Command, String> {
    let mut share_id = None;
    for word in words {
        let word = word.as_str();
        if word.starts_with('-') {
            return Err(unknown_option(word));
        }
        if share_id.is_some() {
            return Err(usage_error("delete takes exactly one share id"));
        }
        share_id = Some(word.to_string());
    }
    match share_id {
        Some(share_id) => Ok(Command::Delete { share_id }),
        None => Err(usage_error("delete requires a share id")),
    }
}

fn parse_open(words: &[String]) -> Result<Command, String> {
    let mut link = None;
    let mut out = None;
    let mut password_prompt = false;
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        if word.starts_with('-') && word != "-" {
            match word {
                "--out" => {
                    reject_repeat(out.is_some(), "--out")?;
                    out = Some(option_value("--out", words, index)?.to_string());
                    index += 2;
                }
                "--password-prompt" => {
                    reject_repeat(password_prompt, "--password-prompt")?;
                    password_prompt = true;
                    index += 1;
                }
                other => return Err(unknown_option(other)),
            }
        } else if link.is_some() {
            return Err(usage_error("open takes exactly one link"));
        } else {
            link = Some(word.to_string());
            index += 1;
        }
    }
    let Some(link) = link else {
        return Err(usage_error("open requires a link"));
    };
    let Some(out) = out else {
        return Err(usage_error("open requires --out"));
    };
    Ok(Command::Open { link, out: std::path::PathBuf::from(out), password_prompt })
}

fn parse_mcp(words: &[String]) -> Result<Command, String> {
    let mut read_root = None;
    let mut write_root = None;
    let mut index = 0;
    while index < words.len() {
        let word = words[index].as_str();
        if word.starts_with('-') {
            match word {
                "--automation-read-root" => {
                    reject_repeat(read_root.is_some(), "--automation-read-root")?;
                    read_root = Some(option_value("--automation-read-root", words, index)?.to_string());
                    index += 2;
                }
                "--automation-write-root" => {
                    reject_repeat(write_root.is_some(), "--automation-write-root")?;
                    write_root = Some(option_value("--automation-write-root", words, index)?.to_string());
                    index += 2;
                }
                other => return Err(unknown_option(other)),
            }
        } else {
            return Err(unexpected_argument("mcp"));
        }
    }
    match (read_root, write_root) {
        (Some(read_root), Some(write_root)) => {
            Ok(Command::Mcp { read_root: std::path::PathBuf::from(read_root), write_root: std::path::PathBuf::from(write_root) })
        }
        _ => Err(usage_error("mcp requires both --automation-read-root and --automation-write-root")),
    }
}

/// Builds a usage error: the message, then USAGE on a new line.
fn usage_error(message: &str) -> String {
    format!("{message}\n{USAGE}")
}

fn unknown_command(word: &str) -> String {
    usage_error(&format!("unknown command '{word}'"))
}

fn unknown_option(word: &str) -> String {
    usage_error(&format!("unknown option '{word}'"))
}

fn unexpected_argument(command: &str) -> String {
    usage_error(&format!("unexpected argument to {command}"))
}

fn reject_repeat(seen: bool, name: &str) -> Result<(), String> {
    if seen { Err(usage_error(&format!("option {name} was given more than once"))) } else { Ok(()) }
}

/// Reads the value that must follow the option at `index`, refusing a
/// missing value or one that starts with `--`. A bare `-` is a value: for
/// `--code` it means "read the code from standard input".
fn option_value<'a>(name: &str, words: &'a [String], index: usize) -> Result<&'a str, String> {
    match words.get(index + 1) {
        Some(value) if !value.starts_with("--") => Ok(value.as_str()),
        _ => Err(usage_error(&format!("option {name} needs a value"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn empty_and_help_parse_to_help() {
        assert_eq!(parse(&args(&[])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["-h"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["help"])), Ok(Command::Help));
    }

    #[test]
    fn enrol_parses_with_optional_name() {
        assert_eq!(
            parse(&args(&["enrol", "--server", "https://s", "--code", "c"])),
            Ok(Command::Enrol { server: "https://s".into(), code: "c".into(), device_name: None })
        );
        assert_eq!(
            parse(&args(&["enrol", "--server", "s", "--code", "c", "--name", "laptop"])),
            Ok(Command::Enrol { server: "s".into(), code: "c".into(), device_name: Some("laptop".into()) })
        );
    }

    #[test]
    fn enrol_requires_server_and_code() -> Result<(), &'static str> {
        let missing_server = parse(&args(&["enrol", "--code", "c"])).err().ok_or("invalid arguments were accepted")?;
        assert!(missing_server.contains("--server"), "{missing_server}");
        let missing_code = parse(&args(&["enrol", "--server", "s"])).err().ok_or("invalid arguments were accepted")?;
        assert!(missing_code.contains("--code"), "{missing_code}");
        Ok(())
    }

    #[test]
    fn bare_commands_parse() {
        assert_eq!(parse(&args(&["status"])), Ok(Command::Status));
        assert_eq!(parse(&args(&["forget"])), Ok(Command::Forget));
        assert_eq!(parse(&args(&["list"])), Ok(Command::List));
    }

    #[test]
    fn bare_commands_refuse_extra_arguments() {
        assert!(parse(&args(&["status", "--json"])).is_err());
        assert!(parse(&args(&["list", "extra"])).is_err());
        assert!(parse(&args(&["forget", "extra"])).is_err());
    }

    #[test]
    fn expiry_forms() {
        assert_eq!(Expiry::parse("1h"), Some(Expiry::Hour));
        assert_eq!(Expiry::parse("1d"), Some(Expiry::Day));
        assert_eq!(Expiry::parse("7d"), Some(Expiry::Week));
        assert_eq!(Expiry::parse("30d"), Some(Expiry::Month));
        assert_eq!(Expiry::parse("2h"), None);
        assert_eq!(Expiry::Hour.seconds(), 3600);
        assert_eq!(Expiry::Day.seconds(), 86400);
        assert_eq!(Expiry::Week.seconds(), 604800);
        assert_eq!(Expiry::Month.seconds(), 2592000);
    }

    #[test]
    fn create_defaults() {
        assert_eq!(
            parse(&args(&["create", "--note", "hello"])),
            Ok(Command::Create {
                note: Note::Text("hello".into()),
                files: vec![],
                expiry: Expiry::Week,
                read_once: true,
                password: PasswordChoice::Generate,
                yes: false,
            })
        );
    }

    #[test]
    fn create_full_form() {
        assert_eq!(
            parse(&args(&[
                "create",
                "--note-file",
                "n.txt",
                "--file",
                "a",
                "--file",
                "b",
                "--expires",
                "1h",
                "--reusable",
                "--no-password",
                "--yes",
            ])),
            Ok(Command::Create {
                note: Note::File(PathBuf::from("n.txt")),
                files: vec![PathBuf::from("a"), PathBuf::from("b")],
                expiry: Expiry::Hour,
                read_once: false,
                password: PasswordChoice::None,
                yes: true,
            })
        );
    }

    #[test]
    fn create_password_variants() {
        let prompt = parse(&args(&["create", "--note", "n", "--password-prompt"]));
        assert!(matches!(prompt, Ok(Command::Create { password: PasswordChoice::Prompt, .. })));
    }

    #[test]
    fn conflicting_pairs_are_refused() {
        assert!(parse(&args(&["create", "--note", "n", "--note-file", "f"])).is_err());
        assert!(parse(&args(&["create", "--note", "n", "--read-once", "--reusable"])).is_err());
        assert!(parse(&args(&["create", "--note", "n", "--password-prompt", "--no-password"])).is_err());
    }

    #[test]
    fn create_needs_a_note_or_file() -> Result<(), &'static str> {
        let message = parse(&args(&["create"])).err().ok_or("invalid arguments were accepted")?;
        assert!(message.contains("--note"), "{message}");
        assert!(message.contains("--file"), "{message}");
        Ok(())
    }

    #[test]
    fn delete_parses_one_share_id() {
        assert_eq!(parse(&args(&["delete", "abc"])), Ok(Command::Delete { share_id: "abc".into() }));
        assert!(parse(&args(&["delete"])).is_err());
        assert!(parse(&args(&["delete", "a", "b"])).is_err());
    }

    #[test]
    fn open_parses_link_and_out() {
        assert_eq!(
            parse(&args(&["open", "link", "--out", "dir"])),
            Ok(Command::Open { link: "link".into(), out: PathBuf::from("dir"), password_prompt: false })
        );
        assert_eq!(
            parse(&args(&["open", "link", "--out", "dir", "--password-prompt"])),
            Ok(Command::Open { link: "link".into(), out: PathBuf::from("dir"), password_prompt: true })
        );
        assert!(matches!(
            parse(&args(&["open", "-", "--out", "dir"])),
            Ok(Command::Open { link, .. }) if link == "-"
        ));
        assert!(parse(&args(&["open", "link"])).is_err());
        assert!(parse(&args(&["open", "a", "b", "--out", "d"])).is_err());
    }

    #[test]
    fn mcp_requires_both_roots() -> Result<(), &'static str> {
        assert_eq!(
            parse(&args(&["mcp", "--automation-read-root", "r", "--automation-write-root", "w",])),
            Ok(Command::Mcp { read_root: PathBuf::from("r"), write_root: PathBuf::from("w") })
        );
        for partial in [vec!["mcp"], vec!["mcp", "--automation-read-root", "r"], vec!["mcp", "--automation-write-root", "w"]] {
            let message = parse(&args(&partial)).err().ok_or("invalid arguments were accepted")?;
            assert!(message.contains("--automation-read-root"), "{message}");
            assert!(message.contains("--automation-write-root"), "{message}");
        }
        Ok(())
    }

    #[test]
    fn code_value_never_appears_in_errors() -> Result<(), &'static str> {
        let secret = "SECRET-CODE-123";
        for words in [
            vec!["enrol", "--code", secret],
            vec!["enrol", "--server", "s", "--code", secret, "--bogus"],
            vec!["enrol", "--server", "s", "--code", secret, "extra"],
            vec!["enrol", "--code", secret, "--server"],
        ] {
            let message = parse(&args(&words)).err().ok_or("invalid arguments were accepted")?;
            assert!(!message.contains(secret), "{message}");
        }
        Ok(())
    }

    #[test]
    fn unknown_command_and_option_show_usage() -> Result<(), &'static str> {
        let unknown_command = parse(&args(&["frobnicate"])).err().ok_or("invalid arguments were accepted")?;
        assert!(unknown_command.contains("frobnicate"), "{unknown_command}");
        assert!(unknown_command.contains(USAGE));
        let unknown_option = parse(&args(&["create", "--note", "n", "--frob"])).err().ok_or("invalid arguments were accepted")?;
        assert!(unknown_option.contains("--frob"), "{unknown_option}");
        assert!(unknown_option.contains(USAGE));
        Ok(())
    }

    #[test]
    fn repeated_option_is_refused() -> Result<(), &'static str> {
        let message =
            parse(&args(&["create", "--note", "n", "--expires", "1h", "--expires", "1d"])).err().ok_or("invalid arguments were accepted")?;
        assert!(message.contains("--expires"), "{message}");
        Ok(())
    }

    #[test]
    fn option_without_value_is_refused() {
        assert!(parse(&args(&["enrol", "--server"])).is_err());
        assert!(parse(&args(&["enrol", "--server", "--code", "c"])).is_err());
        assert!(parse(&args(&["create", "--file", "a", "--file"])).is_err());
    }
}
