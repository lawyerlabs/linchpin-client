//! Parsers for untrusted Tailscale output. Neither parser logs its input.

use serde::Deserialize;
use std::io::{self, BufRead, Read};

const MAX_LINE: usize = 4096;
const MAX_STATUS: usize = 1024 * 1024;
const APPROVAL_PREFIX: &str = "https://login.tailscale.com/a/";

/// Read a complete bounded line; discard oversized or incomplete lines in full.
pub fn read_output_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    line.clear();
    if reader.by_ref().take((MAX_LINE + 1) as u64).read_until(b'\n', line)? == 0 {
        return Ok(false);
    }
    if line.len() > MAX_LINE {
        while !line.ends_with(b"\n") {
            line.clear();
            if reader.by_ref().take((MAX_LINE + 1) as u64).read_until(b'\n', line)? == 0 {
                break;
            }
        }
        line.clear();
    } else if !line.ends_with(b"\n") {
        line.clear();
    }
    Ok(true)
}

/// A sensitive, short-lived sign-in link. Show it only to the user; do not log it.
/// This type intentionally does not implement `Debug` or `Display`.
pub struct ApprovalLink(String);

impl ApprovalLink {
    /// The validated link, for display or an explicit user-initiated browser action.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Parse one complete output line, allowing only surrounding horizontal whitespace.
/// Split command output into bounded lines before calling this function.
pub fn parse_approval_line(line: &str) -> Option<ApprovalLink> {
    if line.len() > MAX_LINE {
        return None;
    }
    let line = line.trim_matches([' ', '\t', '\r']);
    let token = line.strip_prefix(APPROVAL_PREFIX)?;
    if token.is_empty()
        || token == "."
        || token == ".."
        || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
    {
        return None;
    }
    Some(ApprovalLink(line.to_owned()))
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "BackendState")]
    backend_state: String,
    #[serde(rename = "Self")]
    device: Option<Device>,
}

#[derive(Deserialize)]
struct Device {
    #[serde(rename = "DNSName")]
    dns_name: String,
}

/// Return the validated device DNS hostname only when the backend is Running.
/// The hostname may identify the user or organisation; do not log it.
pub fn authenticated_hostname(json: &[u8]) -> Option<String> {
    if json.len() > MAX_STATUS {
        return None;
    }
    let status: Status = serde_json::from_slice(json).ok()?;
    if status.backend_state != "Running" {
        return None;
    }
    let name = status.device?.dns_name;
    let name = name.strip_suffix('.').unwrap_or(&name);
    if name.len() > 253 || !name.is_ascii() {
        return None;
    }
    let labels: Vec<_> = name.split('.').collect();
    if labels.len() < 4 || !labels[labels.len() - 2].eq_ignore_ascii_case("ts") || !labels[labels.len() - 1].eq_ignore_ascii_case("net") {
        return None;
    }
    if labels.iter().any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return None;
    }
    Some(name.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_reader_discards_oversized_and_incomplete_lines() {
        let mut input = format!("{}https://login.tailscale.com/a/secret\nnext\npartial", "x".repeat(MAX_LINE)).as_bytes().to_vec();
        let mut reader = io::Cursor::new(&mut input);
        let mut line = Vec::new();
        assert!(read_output_line(&mut reader, &mut line).unwrap());
        assert!(line.is_empty());
        assert!(read_output_line(&mut reader, &mut line).unwrap());
        assert_eq!(line, b"next\n");
        assert!(read_output_line(&mut reader, &mut line).unwrap());
        assert!(line.is_empty());
        assert!(!read_output_line(&mut reader, &mut line).unwrap());
    }

    #[test]
    fn accepts_only_complete_approval_lines() {
        let link = parse_approval_line("  https://login.tailscale.com/a/abc-XYZ_123\r").unwrap();
        assert_eq!(link.as_str(), "https://login.tailscale.com/a/abc-XYZ_123");
        for line in [
            "https://evil.example/a/abc",
            "https://login.tailscale.com.evil/a/abc",
            "http://login.tailscale.com/a/abc",
            "https://login.tailscale.com/a/",
            "https://login.tailscale.com/a/abc?x=1",
            "https://login.tailscale.com/a/abc/extra",
            "https://login.tailscale.com/a/..",
            "prefix https://login.tailscale.com/a/abc",
            "https://login.tailscale.com/a/abc\nother",
        ] {
            assert!(parse_approval_line(line).is_none());
        }
        assert!(parse_approval_line(&format!("https://login.tailscale.com/a/{}", "a".repeat(4096))).is_none());
    }

    #[test]
    fn running_status_yields_only_valid_device_hostname() {
        let status = br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net."},"User":{"secret":"ignored"}}"#;
        assert_eq!(authenticated_hostname(status).as_deref(), Some("device.example-tailnet.ts.net"));
        for status in [
            r#"{"BackendState":"NeedsLogin","Self":{"DNSName":"device.example.ts.net."}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"ts.net."}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"device.ts.net.evil."}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"-device.example.ts.net."}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"device..example.ts.net."}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"device.example.ts.net/path"}}"#,
            r#"{"BackendState":"Running","Self":null}"#,
            "not json",
        ] {
            assert!(authenticated_hostname(status.as_bytes()).is_none());
        }
        assert!(authenticated_hostname(&vec![b' '; 1024 * 1024 + 1]).is_none());
    }
}
