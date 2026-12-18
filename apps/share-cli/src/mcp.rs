//! `share-cli mcp` (spec §9.3): the share tools for automation, on the shared MCP machinery. It
//! refuses to start without both automation roots (AGENTS.md rule 18). Tool failures are tool
//! results with `isError: true`; none of them contains the link, a password, a token or the
//! enrolment code.

use craft_mcp_server::{Effect, Info, Server, object, string, text_result, tool};
use linchpin_share_client::share::OutputRoot;
use linchpin_share_client::{Client, ClientError, CredentialFile};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Longest accepted request line: a create's note is not a tool argument, so links and ids are
/// the longest values and one megabyte is far above any need.
const MAX_LINE: usize = 1 << 20;

/// Serves MCP over stdio until standard input closes. Both roots must exist and be directories.
pub fn serve(read_root: &Path, write_root: &Path, credentials: PathBuf) -> Result<(), String> {
    let read_root = canonical_dir(read_root, "--automation-read-root")?;
    let write_root = canonical_dir(write_root, "--automation-write-root")?;
    let mut server = Server::new(
        Info { name: "share-cli", title: "Linchpin Share", version: env!("CARGO_PKG_VERSION"), max_line: MAX_LINE },
        ShareTools { credentials, output: OutputRoot::new(&write_root).map_err(error_text) },
    );
    // The read root is checked for rule 18; these tools read nothing from it.
    let _ = read_root;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    server.serve(stdin.lock(), stdout.lock()).map_err(|e| format!("the MCP session failed: {e}"))
}

fn canonical_dir(path: &Path, option: &str) -> Result<PathBuf, String> {
    let shown = path.display();
    let canonical = path.canonicalize().map_err(|e| format!("{option}: the folder does not exist or cannot be read: {shown} ({e})"))?;
    if !canonical.is_dir() {
        return Err(format!("{option}: not a folder: {shown}"));
    }
    Ok(canonical)
}

/// The share tools over one credential file.
struct ShareTools {
    credentials: PathBuf,
    /// Directory-scoped IO prevents escape even if a path is replaced by a symlink.
    output: Result<OutputRoot, String>,
}

/// The tools, for tests that call them directly. `write_root` must be a canonical folder.
pub fn tools(credentials: PathBuf, write_root: PathBuf) -> impl Tools {
    ShareTools { credentials, output: OutputRoot::new(&write_root).map_err(error_text) }
}

// Callers of `tools` need the trait in scope to call it.
pub use craft_mcp_server::Tools;

impl Tools for ShareTools {
    fn instructions(&self) -> String {
        "Tools for Linchpin Share: list and delete the device's shares, report device status, and open a share link into a folder inside the write root. `share.create` is unavailable: uploads wait for an authorized review flow.".into()
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool(
                "share.list",
                "List shares",
                "The device's shares: id, state, expiry, read-once, password, and each open.",
                object(json!({}), &[]),
                Effect::ReadOnly,
            ),
            tool(
                "share.delete",
                "Delete a share",
                "Deletes one of the device's shares and its stored ciphertext.",
                object(json!({"share_id": string("the share's id, as share.list reports it")}), &["share_id"]),
                Effect::Files,
            ),
            tool(
                "share.device.status",
                "Device status",
                "Whether this device is enrolled, and with which server.",
                object(json!({}), &[]),
                Effect::ReadOnly,
            ),
            tool(
                "share.open",
                "Open a share link",
                "Claims and decrypts a share link into `out`, a folder relative to the write root.",
                object(
                    json!({
                        "link": string("the full Linchpin Share link, including the part after '#'"),
                        "out": string("the output folder, relative to the write root; it must not escape it"),
                        "password": string("the share's password, when it has one"),
                    }),
                    &["link", "out"],
                ),
                Effect::Files,
            ),
            tool(
                "share.create",
                "Create a share",
                "Unavailable: uploads through automation wait for an equivalent authorized review flow.",
                object(json!({}), &[]),
                Effect::Files,
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match self.try_call(name, args) {
            Ok(result) => result,
            Err(message) => text_result(message, true),
        }
    }
}

impl ShareTools {
    fn client(&self) -> Client {
        Client::new(CredentialFile::new(self.credentials.clone()))
    }

    fn try_call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "share.list" => self.share_list(),
            "share.delete" => self.share_delete(args),
            "share.device.status" => self.device_status(),
            "share.open" => self.share_open(args),
            "share.create" => Err(
                "share.create is unavailable: upload through automation waits for an equivalent authorized review flow (ADR 0007). Nothing was uploaded.".into(),
            ),
            other => Err(format!("unknown tool `{other}`")),
        }
    }

    fn share_list(&mut self) -> Result<Value, String> {
        let list = self.client().list().map_err(error_text)?;
        let shares: Vec<Value> = list
            .shares
            .iter()
            .map(|share| {
                json!({
                    "share_id": share.share_id,
                    "state": share.state,
                    "expires_at": share.expires_at.to_string(),
                    "read_once": share.read_once,
                    "has_password": share.has_password,
                    "opens": share.opens.iter().map(|open| json!({"at": open.at.to_string(), "completed": open.completed})).collect::<Vec<Value>>(),
                })
            })
            .collect();
        Ok(text_result(json!(shares).to_string(), false))
    }

    fn share_delete(&mut self, args: &Value) -> Result<Value, String> {
        let share_id = args.get("share_id").and_then(Value::as_str).ok_or("share.delete: `share_id` must be a string")?;
        self.client().delete(share_id).map_err(error_text)?;
        Ok(text_result(format!("Deleted share {share_id}."), false))
    }

    fn device_status(&mut self) -> Result<Value, String> {
        let status = self.client().status().map_err(error_text)?;
        let text = match status {
            linchpin_share_client::DeviceStatus::NotEnrolled => json!({"enrolled": false}),
            linchpin_share_client::DeviceStatus::Enrolled { server, device_id, .. } => {
                json!({"enrolled": true, "server": server, "device_id": device_id})
            }
        };
        Ok(text_result(text.to_string(), false))
    }

    fn share_open(&mut self, args: &Value) -> Result<Value, String> {
        let link = args.get("link").and_then(Value::as_str).ok_or("share.open: `link` must be a string")?;
        let out = args.get("out").and_then(Value::as_str).ok_or("share.open: `out` must be a string")?;
        let password = match args.get("password").and_then(Value::as_str) {
            Some(text) => Some(linchpin_share_workflow::keys::Password::new(text).map_err(|_| "share.open: the password must not be empty")?),
            None => None,
        };
        let root = self.output.as_ref().map_err(Clone::clone)?;
        let opened = root.open(link, password.as_ref(), Path::new(out)).map_err(|error| match error {
            ClientError::PasswordRequired => "This share has a password; give it in the `password` argument.".to_owned(),
            other => error_text(other),
        })?;
        let files: Vec<String> = opened.files.iter().map(|path| path.display().to_string()).collect();
        let result = json!({
            "note": opened.note,
            "files": files,
            "completed": opened.completed,
            "warning": if opened.completed { None } else { Some("the server was not told the message was opened") },
        });
        Ok(text_result(result.to_string(), false))
    }
}

/// A client error as a tool message. It never names the link, a token or a key.
fn error_text(error: ClientError) -> String {
    match error {
        ClientError::NotEnrolled => "this device is not enrolled; enrol it with `share-cli enrol` first".into(),
        other => other.to_string(),
    }
}
