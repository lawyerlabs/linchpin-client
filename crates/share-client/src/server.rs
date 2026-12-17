//! The service's address. A sender types it once, at enrolment. It must be `https://`, except
//! plain `http://` to a literal loopback address for tests on one machine (the service has the
//! same rule for its public URL).

use crate::error::{ClientError, Result};
use std::net::IpAddr;

/// A checked server address with no trailing slash, path, query, fragment or user part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerUrl(String);

impl ServerUrl {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.strip_suffix('/').unwrap_or(text);
        let (secure, authority) = if let Some(rest) = text.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = text.strip_prefix("http://") {
            (false, rest)
        } else {
            return Err(ClientError::InvalidServer);
        };
        let bad = |c: char| c.is_whitespace() || c.is_control() || "/?#@\\".contains(c);
        if authority.is_empty() || authority.chars().any(bad) {
            return Err(ClientError::InvalidServer);
        }
        if !secure && !is_loopback(authority) {
            return Err(ClientError::InvalidServer);
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The full URL of `path`, which starts with `/`.
    pub(crate) fn join(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }
}

/// Whether `authority` (`host[:port]`) names a literal loopback address.
fn is_loopback(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((host, port)) if port.is_empty() || port.starts_with(':') => host,
            _ => return false,
        },
        None => authority.rsplit_once(':').map_or(authority, |(host, _)| host),
    };
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_loopback_http_is_accepted() -> std::result::Result<(), Box<dyn std::error::Error>> {
        for good in ["https://share.example.test", "https://share.example.test:8443/", "http://127.0.0.1:7000", "http://[::1]:7000"] {
            assert!(ServerUrl::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "http://share.example.test",
            "http://localhost:7000",
            "http://127.0.0.1.example.test",
            "https://share.example.test/api",
            "https://user@share.example.test",
            "https://share.example.test?x=1",
            "ftp://share.example.test",
            "https://",
            "share.example.test",
        ] {
            assert!(ServerUrl::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(ServerUrl::parse("https://a.example.test/")?.join("/api"), "https://a.example.test/api");
        Ok(())
    }
}
