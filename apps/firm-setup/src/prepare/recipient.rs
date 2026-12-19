//! The firm recipient public URL for the staff pilot (T04c): the address the
//! Share service announces for share links. Validation is pure and network-free
//! so the whole policy is exercised on Linux; the caller supplies the staff
//! device hostname, so operator decision #4 — the recipient node is separate and
//! the staff node's own hostname is never a recipient URL — is testable too.
//!
//! Unlike [`super::mail_init::OWNER_MAIL_ENV`], the recipient URL is not a
//! secret: no child process removes it and there is no exposure window to track.
//! The asymmetry with the owner-mail channel is deliberate, not an oversight.

/// The pilot's synthetic recipient URL. A production build refuses it and
/// requires the real firm recipient URL.
pub const FIXTURE_RECIPIENT_URL: &str = "https://recipient.example.invalid";

/// Environment variable carrying the firm recipient public URL as plain text.
///
/// shortcut: env var is the interim recipient-URL input channel (the same
/// interim as owner mail); upgrade: an interactive Setup prompt.
pub const RECIPIENT_URL_ENV: &str = "LINCHPIN_RECIPIENT_URL";

/// Overall bound: `https://` + a 253-byte host + `:` + a five-digit port.
const MAX_LENGTH: usize = 8 + 253 + 1 + 5;

/// The public ports Tailscale Funnel allows: the recipient edge funnels only on
/// these (operator decision #4). Owned here; `recipient_policy` reuses it so the
/// recipient-URL check and the serve-status policy cannot drift apart.
pub(crate) const FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000];

/// A validated, normalized recipient URL: `https://host[:port]` with a lowercased
/// host and no path, query or fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipientUrl(String);

impl RecipientUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    /// The normalized authority as (host, optional port).
    fn host_port(&self) -> (&str, Option<u16>) {
        let authority = self.0.strip_prefix("https://").unwrap_or(&self.0);
        match authority.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()),
            None => (authority, None),
        }
    }
}

/// Why a recipient URL cannot be used. Fixed phrases; no variant quotes the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientError {
    /// A production build requires `LINCHPIN_RECIPIENT_URL` and it is unset.
    Missing,
    /// The `LINCHPIN_RECIPIENT_URL` value is present but not valid Unicode text.
    Input,
    /// Not a plain `https://host[:port]` (wrong scheme, userinfo, path, query or fragment).
    Invalid,
    /// A reserved or synthetic domain (RFC 2606 / RFC 6761).
    Synthetic,
    /// The recipient host is the staff device's own hostname (decision #4).
    StaffHost,
    /// The announced URL does not name the recipient node's own host, or its
    /// port is not an approved Funnel port.
    Mismatch,
}

impl RecipientError {
    /// A fixed operator-facing phrase for the launcher. Never quotes the input.
    pub fn recovery(self) -> &'static str {
        match self {
            Self::Missing => "A production build requires the firm recipient URL; set the Linchpin recipient URL.",
            Self::Input => "The Linchpin recipient URL setting is not valid text.",
            Self::Invalid => "The firm recipient URL must be a plain https:// host, optionally with a port, and no path, query or fragment.",
            Self::Synthetic => "The firm recipient URL uses a reserved synthetic domain; set the firm's real recipient host.",
            Self::StaffHost => "The recipient URL must name a recipient node, never the staff device's own hostname.",
            Self::Mismatch => "The announced recipient URL must name the recipient node's own host on an approved Funnel port (443, 8443 or 10000).",
        }
    }
}

/// Reads [`RECIPIENT_URL_ENV`] from the environment, if the deployment set it.
/// Unset is `Ok(None)`; present but not valid text is refused, never a silent
/// fallback to the fixture.
pub fn from_env() -> Result<Option<String>, RecipientError> {
    match std::env::var(RECIPIENT_URL_ENV) {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(RecipientError::Input),
        Ok(text) => Ok(Some(text)),
    }
}

/// Validates a firm recipient public URL: `https` only, a syntactically valid DNS
/// host, an optional port, and nothing after the authority. Refuses RFC 2606 / RFC
/// 6761 reserved and synthetic domains, and — per operator decision #4 — a host
/// equal to the staff device's own hostname (case- and trailing-dot-insensitive).
/// The returned URL is normalized: host lowercased, nothing else changed.
pub fn public_url(input: &str, staff_hostname: &str) -> Result<RecipientUrl, RecipientError> {
    if input.len() > MAX_LENGTH {
        return Err(RecipientError::Invalid);
    }
    let Some(rest) = input.strip_prefix("https://") else {
        return Err(RecipientError::Invalid);
    };
    // The authority ends before any path, query, fragment, userinfo or whitespace.
    if rest.is_empty() || rest.bytes().any(|byte| matches!(byte, b'/' | b'?' | b'#' | b'@' | b' ' | b'\t' | b'\r' | b'\n')) {
        return Err(RecipientError::Invalid);
    }
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) => {
            if host.is_empty() || port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(RecipientError::Invalid);
            }
            let Ok(number) = port.parse::<u16>() else {
                return Err(RecipientError::Invalid);
            };
            if number == 0 {
                return Err(RecipientError::Invalid);
            }
            (host, Some(number))
        }
        None => (rest, None),
    };
    // A fully-qualified trailing dot is accepted and normalized away.
    let host = host.strip_suffix('.').unwrap_or(host);
    if !valid_host(host) {
        return Err(RecipientError::Invalid);
    }
    let host = host.to_ascii_lowercase();
    if is_synthetic(&host) {
        return Err(RecipientError::Synthetic);
    }
    if same_host(&host, staff_hostname) {
        return Err(RecipientError::StaffHost);
    }
    Ok(RecipientUrl(match port {
        Some(port) => format!("https://{host}:{port}"),
        None => format!("https://{host}"),
    }))
}

/// Whether `url` names the recipient node's own host on an approved Funnel port.
/// `node_hostname` is the recipient node's Tailscale DNS name. Host comparison is
/// case- and trailing-dot-insensitive; a URL with no port implies 443.
/// Fixed phrase on refusal; never quotes either input.
pub fn matches_recipient_node(url: &RecipientUrl, node_hostname: &str) -> Result<(), RecipientError> {
    let (host, port) = url.host_port();
    if !same_host(host, node_hostname) {
        return Err(RecipientError::Mismatch);
    }
    if !FUNNEL_PORTS.contains(&port.unwrap_or(443)) {
        return Err(RecipientError::Mismatch);
    }
    Ok(())
}

/// Whether `host` is a syntactically valid DNS name: at least two labels, each
/// 1–63 bytes of ASCII letters, digits or `-`, not starting or ending with `-`,
/// no empty label, at most 253 bytes. Mirrors `tailscale_auth::valid_hostname`
/// without requiring a `ts.net` suffix — the firm may use its own domain.
fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || !host.is_ascii() {
        return false;
    }
    let labels: Vec<_> = host.split('.').collect();
    // Real TLDs start with a letter; a digit-led last label is an IPv4 literal
    // (decimal, hex `0x…` or octal), never a DNS host.
    labels.len() >= 2
        && !labels.last().is_some_and(|tld| tld.bytes().next().is_some_and(|byte| byte.is_ascii_digit()))
        && !labels.iter().any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// Whether `host` is reserved by RFC 2606 / RFC 6761 — a `.invalid`, `.test`,
/// `.example` or `.localhost` TLD, or a reserved `example.com`/`net`/`org`
/// documentation domain — so it can never name a real recipient node.
fn is_synthetic(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host.rsplit('.').next().is_some_and(|tld| matches!(tld, "invalid" | "test" | "example" | "localhost")) {
        return true;
    }
    ["example.com", "example.net", "example.org"]
        .iter()
        .any(|domain| host == *domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.')))
}

/// Whether two hostnames name the same host, ignoring case and one trailing dot.
fn same_host(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('.').to_ascii_lowercase(), b.trim_end_matches('.').to_ascii_lowercase());
    !a.is_empty() && a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAFF: &str = "staff.tailnet.ts.net";

    #[test]
    fn a_plain_https_host_is_accepted_and_normalized() {
        assert_eq!(public_url("https://Recipient.Firm.Com", STAFF).unwrap().as_str(), "https://recipient.firm.com");
        assert_eq!(public_url("https://share.firm.com:8443", STAFF).unwrap().as_str(), "https://share.firm.com:8443");
    }

    #[test]
    fn a_non_https_or_non_authority_url_is_refused() {
        for bad in [
            "http://recipient.firm.com",
            "recipient.firm.com",
            "https://",
            "https://recipient.firm.com/",
            "https://recipient.firm.com/share",
            "https://recipient.firm.com?x=1",
            "https://recipient.firm.com#frag",
            "https://user@recipient.firm.com",
            "https://recipient.firm.com:0",
            "https://recipient.firm.com:99999",
            "https://recipient.firm.com:ab",
            "https://recipient.firm.com: ",
            "https://-bad.firm.com",
            "https://firm",
            "https://recipient..firm.com",
            "https://127.0.0.1",
            "https://10.0.0.5:8443",
            "https://100.64.0.1",
            "https://0x7f.0x0.0x0.0x1",
            "https://127.1",
        ] {
            assert_eq!(public_url(bad, STAFF), Err(RecipientError::Invalid), "accepted {bad:?}");
        }
    }

    #[test]
    fn a_reserved_or_synthetic_domain_is_refused() {
        for bad in [
            "https://recipient.example.invalid",
            "https://staff.mail.invalid",
            "https://recipient.firm.test",
            "https://recipient.example",
            "https://recipient.localhost",
            "https://example.com",
            "https://recipient.example.net",
            "https://x.example.org",
        ] {
            assert_eq!(public_url(bad, STAFF), Err(RecipientError::Synthetic), "accepted {bad:?}");
        }
        // The synthetic fixture is refused too.
        assert_eq!(public_url(FIXTURE_RECIPIENT_URL, STAFF), Err(RecipientError::Synthetic));
    }

    #[test]
    fn the_staff_devices_own_hostname_is_never_a_recipient_url() {
        assert_eq!(public_url("https://staff.tailnet.ts.net", STAFF), Err(RecipientError::StaffHost));
        assert_eq!(public_url("https://STAFF.Tailnet.TS.NET", STAFF), Err(RecipientError::StaffHost), "case-insensitive");
        assert_eq!(public_url("https://staff.tailnet.ts.net.", STAFF), Err(RecipientError::StaffHost), "trailing dot ignored");
        // A different node under the same tailnet is accepted.
        assert!(public_url("https://recipient.tailnet.ts.net", STAFF).is_ok());
    }

    #[test]
    fn approved_funnel_ports_on_the_recipient_node_match() {
        const NODE: &str = "recipient.tailnet.ts.net";
        for input in [
            "https://recipient.tailnet.ts.net",
            "https://recipient.tailnet.ts.net:443",
            "https://recipient.tailnet.ts.net:8443",
            "https://recipient.tailnet.ts.net:10000",
        ] {
            let url = public_url(input, STAFF).unwrap();
            assert_eq!(matches_recipient_node(&url, NODE), Ok(()), "{input}");
        }
        // Case and a trailing dot on the node hostname still match.
        let url = public_url("https://recipient.tailnet.ts.net:8443", STAFF).unwrap();
        assert_eq!(matches_recipient_node(&url, "RECIPIENT.Tailnet.TS.NET."), Ok(()));
    }

    #[test]
    fn wrong_host_or_unapproved_port_is_a_mismatch() {
        const NODE: &str = "recipient.tailnet.ts.net";
        for input in [
            "https://recipient.tailnet.ts.net:844",
            "https://recipient.tailnet.ts.net:80",
            "https://recipient.tailnet.ts.net:8080",
            "https://other.tailnet.ts.net:8443",
            "https://recipient.firm.com:8443",
        ] {
            let url = public_url(input, STAFF).unwrap();
            assert_eq!(matches_recipient_node(&url, NODE), Err(RecipientError::Mismatch), "{input}");
        }
        let url = public_url("https://recipient.tailnet.ts.net", STAFF).unwrap();
        assert_eq!(matches_recipient_node(&url, ""), Err(RecipientError::Mismatch));
    }

    #[test]
    fn a_refusal_never_echoes_the_input() {
        for bad in ["not a url", "https://bad/invalid path", "https://recipient.example.invalid"] {
            let error = public_url(bad, STAFF).unwrap_err();
            assert!(!error.recovery().contains(bad), "recovery echoed the input");
        }
        // A mismatch refusal must not echo either input.
        let url = public_url("https://recipient.tailnet.ts.net:8080", STAFF).unwrap();
        let error = matches_recipient_node(&url, "other.tailnet.ts.net").unwrap_err();
        assert!(!error.recovery().contains(url.as_str()));
        assert!(!error.recovery().contains("other.tailnet.ts.net"));
    }

    #[test]
    fn every_recipient_error_has_a_fixed_recovery_phrase() {
        for error in [
            RecipientError::Missing,
            RecipientError::Input,
            RecipientError::Invalid,
            RecipientError::Synthetic,
            RecipientError::StaffHost,
            RecipientError::Mismatch,
        ] {
            assert!(!error.recovery().is_empty());
        }
    }
}
