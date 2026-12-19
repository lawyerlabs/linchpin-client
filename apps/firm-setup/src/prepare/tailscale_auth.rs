//! Parsers for untrusted Tailscale output and for a device's saved identity.
//! Neither parser logs its input.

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
    #[serde(default, rename = "Health")]
    health: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Device {
    #[serde(rename = "DNSName")]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", default)]
    ips: Vec<String>,
}

/// Whether `name` is a syntactically valid Tailscale device DNS name:
/// at least one node label under a `*.ts.net` tailnet suffix.
fn valid_hostname(name: &str) -> bool {
    if name.len() > 253 || !name.is_ascii() {
        return false;
    }
    let labels: Vec<_> = name.split('.').collect();
    if labels.len() < 4 || !labels[labels.len() - 2].eq_ignore_ascii_case("ts") || !labels[labels.len() - 1].eq_ignore_ascii_case("net") {
        return false;
    }
    !labels.iter().any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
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
    valid_hostname(name).then(|| name.to_ascii_lowercase())
}

/// The device's own Tailscale IPv4 (100.64.0.0/10) from a running backend, or None.
/// The address may identify the node; do not log it.
pub fn tailscale_ipv4(json: &[u8]) -> Option<std::net::Ipv4Addr> {
    if json.len() > MAX_STATUS {
        return None;
    }
    let status: Status = serde_json::from_slice(json).ok()?;
    if status.backend_state != "Running" {
        return None;
    }
    status.device?.ips.iter().find_map(|entry| {
        let addr: std::net::Ipv4Addr = entry.parse().ok()?;
        let octets = addr.octets();
        (octets[0] == 100 && (64..=127).contains(&octets[1])).then_some(addr)
    })
}

/// Whether a `status --json` result reports at least one health problem.
/// True only when the JSON parses and `Health` is present and non-empty; an
/// absent, null or empty `Health`, or malformed JSON, is not unhealthy.
/// The problem strings can name hosts or domains, so this returns only a flag
/// and never the contents.
pub fn unhealthy(json: &[u8]) -> bool {
    if json.len() > MAX_STATUS {
        return false;
    }
    let Ok(status) = serde_json::from_slice::<Status>(json) else {
        return false;
    };
    status.health.is_some_and(|health| !health.is_empty())
}

/// The authenticated hostname of one enrolled device, persisted so a restart
/// reconnects the same identity without re-enrolling.
///
/// A device that reappears on another tailnet or under another hostname is
/// refused rather than silently adopted, so a stale or misconfigured daemon
/// cannot attach this device's saved state to an unexpected network. The
/// expected identity is the device's own saved hostname; there is deliberately
/// no injected domain or default, so no production value is hard-coded here.
pub struct SavedIdentity(String);

impl SavedIdentity {
    /// Validate and normalize a hostname read from saved state or live status.
    pub fn parse(hostname: &str) -> Option<Self> {
        let hostname = hostname.strip_suffix('.').unwrap_or(hostname);
        valid_hostname(hostname).then(|| Self(hostname.to_ascii_lowercase()))
    }

    /// The normalized hostname to persist and compare against.
    pub fn hostname(&self) -> &str {
        &self.0
    }

    /// Whether a `status --json` result authenticates exactly this hostname.
    /// Not running, a different hostname, or a different tailnet all refuse.
    pub fn accepts(&self, json: &[u8]) -> bool {
        authenticated_hostname(json).as_deref() == Some(self.0.as_str())
    }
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

    #[test]
    fn saved_identity_locks_reconnection_to_the_same_tailnet_and_hostname() {
        let saved = SavedIdentity::parse("device.example-tailnet.ts.net").unwrap();
        assert_eq!(saved.hostname(), "device.example-tailnet.ts.net");
        assert!(saved.accepts(br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net."}}"#));
        // Another tailnet, and another host in the same tailnet, both refuse.
        assert!(!saved.accepts(br#"{"BackendState":"Running","Self":{"DNSName":"device.other-tailnet.ts.net."}}"#));
        assert!(!saved.accepts(br#"{"BackendState":"Running","Self":{"DNSName":"intruder.example-tailnet.ts.net."}}"#));
        for status in [
            r#"{"BackendState":"NeedsLogin","Self":{"DNSName":"device.example-tailnet.ts.net."}}"#,
            r#"{"BackendState":"Running","Self":null}"#,
            "not json",
        ] {
            assert!(!saved.accepts(status.as_bytes()), "accepted {status}");
        }
    }

    #[test]
    fn saved_identity_normalizes_valid_hosts_and_rejects_invalid_ones() {
        assert_eq!(SavedIdentity::parse("DEVICE.Example-Tailnet.TS.NET.").unwrap().hostname(), "device.example-tailnet.ts.net");
        for value in ["", "ts.net.", "device.ts.net.evil", "-device.example.ts.net", "device..example.ts.net", "device.example.ts.net/path"] {
            assert!(SavedIdentity::parse(value).is_none(), "accepted {value}");
        }
    }

    #[test]
    fn a_running_status_without_health_is_not_unhealthy() {
        let status = br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net."}}"#;
        assert_eq!(authenticated_hostname(status).as_deref(), Some("device.example-tailnet.ts.net"));
        assert!(!unhealthy(status));
    }

    #[test]
    fn a_null_health_is_not_unhealthy() {
        assert!(!unhealthy(br#"{"BackendState":"Running","Self":{"DNSName":"device.example.ts.net."},"Health":null}"#));
    }

    #[test]
    fn an_empty_health_is_not_unhealthy() {
        assert!(!unhealthy(br#"{"BackendState":"Running","Self":{"DNSName":"device.example.ts.net."},"Health":[]}"#));
    }

    #[test]
    fn a_cert_fetch_warning_is_unhealthy_while_the_hostname_still_parses() {
        let status = br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net."},"Health":["Fetching TLS certificate via ACME for: node.example.ts.net"]}"#;
        assert!(unhealthy(status));
        // The two gates are independent: an unhealthy node can still have a valid identity.
        assert_eq!(authenticated_hostname(status).as_deref(), Some("device.example-tailnet.ts.net"));
    }

    #[test]
    fn malformed_status_is_not_unhealthy_and_yields_no_hostname() {
        assert!(!unhealthy(b"not json"));
        assert!(authenticated_hostname(b"not json").is_none());
    }

    #[test]
    fn running_status_yields_first_cgnat_ipv4() {
        let status =
            br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["100.64.0.1","fd7a:115c:a1e0::1"]}}"#;
        assert_eq!(tailscale_ipv4(status), Some("100.64.0.1".parse().unwrap()));
        // Malformed and non-CGNAT entries are skipped; a later valid entry wins.
        let status = br#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["not-an-ip","192.168.1.1","100.100.0.2"]}}"#;
        assert_eq!(tailscale_ipv4(status), Some("100.100.0.2".parse().unwrap()));
        for status in [
            r#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["fd7a:115c:a1e0::1"]}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net."}}"#,
            r#"{"BackendState":"NeedsLogin","Self":{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["100.64.0.1"]}}"#,
            r#"{"BackendState":"Running","Self":{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["192.168.1.1","127.0.0.1","10.0.0.1"]}}"#,
            r#"{"BackendState":"Running","Self":null}"#,
            "not json",
        ] {
            assert!(tailscale_ipv4(status.as_bytes()).is_none(), "accepted {status}");
        }
        assert!(tailscale_ipv4(&vec![b' '; MAX_STATUS + 1]).is_none());
    }

    #[test]
    fn cgnat_boundaries_are_inclusive_at_64_and_127_only() {
        for (entry, accepted) in [
            ("100.63.255.255", false),
            ("100.64.0.0", true),
            ("100.127.255.255", true),
            ("100.128.0.0", false),
            ("99.127.0.1", false),
            ("101.64.0.1", false),
        ] {
            let status = format!(r#"{{"BackendState":"Running","Self":{{"DNSName":"device.example-tailnet.ts.net.","TailscaleIPs":["{entry}"]}}}}"#);
            assert_eq!(tailscale_ipv4(status.as_bytes()).is_some(), accepted, "{entry}");
        }
    }
}
