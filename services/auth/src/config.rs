//! Startup configuration for the auth service (plan D4): a deployment-owned
//! JSON document, parsed with serde and fully validated before any listener
//! opens. The concrete document shape is:
//!
//! ```json
//! {
//!   "server_address": "https://auth.firm.example.invalid",
//!   "rp_id": "firm.example.invalid",
//!   "allowed_origins": ["https://auth.firm.example.invalid"],
//!   "tls": "reverse_proxy",
//!   "bind_address": "127.0.0.1:8080",
//!   "data_directory": "/var/lib/linchpin-auth",
//!   "email_delivery": { "executable": "/usr/sbin/sendmail" }
//! }
//! ```
//!
//! The firm image uses a configured SMTP relay for Auth notices. Operators
//! can also supply a sendmail-compatible executable.
//!
//! ```json
//! "email_delivery": { "smtp": { "host": "smtp.example.invalid", "port": 587, "tls": "starttls",
//!                               "username": "auth", "password_file": "/run/secrets/smtp",
//!                               "from": "auth@example.invalid" } }
//! ```
//!
//! `"email_delivery": "disabled"` is the explicit choice to run without mail.
//! Sign-in codes and notices are then off. It is never a default: an omitted
//! field is still an error.
//!
//! `"mail_file": "/var/lib/linchpin/mail/mail.json"` replaces `email_delivery`.
//! That private file holds the same value, and the application reads it too, so
//! the firm has one mail setting (ADR 0023). A document with both is refused.
//!
//! Two concrete choices, per the draft and plan D4/D7:
//!
//! - `tls: "reverse_proxy"` preserves the legacy proxy-terminated setup.
//!   `tls: "private_firm"` requires `private_tls` with absolute `certificate`,
//!   `ca`, and `key` PEM paths and a separate staff listener. The full listener
//!   serves verified TLS on loopback, while the staff listener remains filtered HTTP
//!   for a private HTTPS ingress proxy.
//! - The optional `staff_bind_address` adds a separate staff-only listener.
//!   Both listeners must bind distinct loopback addresses; operators must
//!   provide private HTTPS proxying and keep the full listener private.
//!   Omitting the field preserves the legacy single-listener behavior.
//! - `staff_proxy: "tailscale_serve"` says that only Tailscale Serve connects to
//!   the staff listener. The sign-in limits then count the tailnet device that
//!   Serve names in `X-Forwarded-For`. Without the setting, the header is ignored
//!   and all people behind the proxy share one limit.
//! - `email_delivery.executable` is the absolute path to an operator-owned,
//!   local sendmail-compatible executable. The service runs it directly with
//!   a fixed argv (no shell) and hands the message to its standard input.
//! - `email_delivery.smtp` selects SMTP submission. `tls` is `implicit`,
//!   `starttls`, or `plain` (loopback hosts only); the certificate is always
//!   verified. The password lives in the absolute `password_file`, read at
//!   start-up; the configuration never holds the password itself, and unknown
//!   fields are rejected.
//!
//! The audited emergency public-bind override is not a configuration field:
//! it is an explicit CLI flag the parent passes to [`Config::validate`], and
//! validation reports whether it was actually applied so the parent can
//! record the high-severity audit event before opening the listener.
//!
//! No request may ever be authenticated or authorized from forwarding or
//! identity headers (ADR 0012 §4): runtime authorization derives only from
//! this service's own store, and this configuration has no field that could
//! enable header-based identity. Filesystem safety of `data_directory`
//! (symlinks, ownership, permissions) is enforced when the store opens, not
//! here; validation only requires the documented absolute paths.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use serde::Deserialize;
use url::{Host, Url};

/// Configuration load or validation failure. `Display` is a fixed phrase that
/// never quotes operator input; details stay in [`Debug`], like the store
/// error type.
#[derive(Debug)]
pub enum ConfigError {
    /// The document is not valid JSON or does not match the documented
    /// schema: a missing field, an unknown field (which also blocks
    /// credential-shaped additions) or a value of the wrong shape.
    Malformed(serde_json::Error),
    /// A field failed a documented validation rule. The payload is a fixed
    /// reason phrase.
    Invalid(&'static str),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(_) => {
                write!(f, "configuration file did not parse as the documented JSON schema")
            }
            Self::Invalid(reason) => write!(f, "configuration: {reason}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Malformed(error) => Some(error),
            Self::Invalid(_) => None,
        }
    }
}

impl From<serde_json::Error> for ConfigError {
    fn from(error: serde_json::Error) -> Self {
        Self::Malformed(error)
    }
}

/// TLS termination point for the full listener.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Tls {
    ReverseProxy,
    /// Full router uses TLS on loopback; staff routes use a separate HTTP listener.
    PrivateFirm,
}

/// The proxy in front of the staff listener, when Auth may trust its client address.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StaffProxy {
    /// Serve replaces any `X-Forwarded-For` from the client with the device's tailnet address.
    TailscaleServe,
}

/// Operator-provisioned PEM files for the private full-router listener.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrivateTls {
    /// Absolute path to the certificate chain.
    pub certificate: String,
    /// Absolute path to the dedicated CA bundle used by the firm client.
    pub ca: String,
    /// Absolute path to the server private key.
    pub key: String,
}

/// The mail setting: the local sendmail-compatible executable, SMTP submission,
/// or the explicit word `"disabled"`. One shape shared with linchpin-app.
pub use linchpin_sendmail::MailSetting as EmailSetting;

/// The deployment-owned startup configuration. Field names and validation
/// order follow the draft's Configuration section.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Canonical HTTPS origin of the stable private hostname.
    pub server_address: String,
    /// WebAuthn Relying Party ID: a lowercase registrable DNS name equal to
    /// the `server_address` hostname or a label-boundary parent of it.
    pub rp_id: String,
    /// For this pilot: exactly the `server_address` origin.
    pub allowed_origins: Vec<String>,
    /// TLS termination mode; see [`Tls`].
    pub tls: Tls,
    /// Required only in private firm mode.
    #[serde(default, deserialize_with = "optional_private_tls")]
    pub private_tls: Option<PrivateTls>,
    /// Literal IP and port to bind. Loopback is the deployment convention.
    pub bind_address: String,
    /// Optional loopback-only listener exposing only browser and native routes.
    #[serde(default, deserialize_with = "optional_address")]
    pub staff_bind_address: Option<String>,
    /// See [`StaffProxy`]. Needs `staff_bind_address`.
    #[serde(default)]
    pub staff_proxy: Option<StaffProxy>,
    /// Absolute path to the private service state directory.
    pub data_directory: String,
    /// The mail transport, or mail explicitly off; see [`EmailSetting`].
    /// Exactly one of this and `mail_file` is required.
    #[serde(default, deserialize_with = "optional_email")]
    pub email_delivery: Option<EmailSetting>,
    /// Absolute path to the firm mail setting that the application also reads.
    #[serde(default, deserialize_with = "optional_address")]
    pub mail_file: Option<String>,
}

/// A configuration that passed validation, ready for the parent to open the
/// listener and start serving.
#[derive(Debug)]
pub struct ValidatedConfig {
    /// The validated configuration.
    pub config: Config,
    /// The literal IP and port the listener must bind.
    pub bind: SocketAddr,
    /// Optional distinct loopback listener for staff routes.
    pub staff_bind: Option<SocketAddr>,
    /// True when the audited emergency public-bind override was applied:
    /// the explicit flag was supplied and the configured bind needed it. The
    /// parent must record the high-severity audit event before opening the
    /// listener whenever this is true, and never otherwise.
    pub public_bind_override: bool,
}

impl Config {
    /// Parses the configuration document. Schema violations — missing or
    /// unknown fields, wrong shapes — fail here, before any rule runs.
    pub fn from_json(text: &str) -> Result<Self, ConfigError> {
        Ok(serde_json::from_str(text)?)
    }

    /// Validates the configuration in the draft's field order: server address,
    /// RP ID, allowed origins, TLS, bind address, data directory, email
    /// delivery. It reads no file. Private TLS additionally requires a split loopback listener
    /// and both absolute PEM paths.
    pub fn validate(self, public_bind_override: bool) -> Result<ValidatedConfig, ConfigError> {
        let (server_origin, server_host) =
            canonical_https_origin(&self.server_address, "server_address is not a canonical HTTPS origin with a DNS hostname")?;
        // The RP ID must be lowercase so passkey registration later compares
        // the same string the browser sees; a dotted-quad address is refused
        // even though it looks like DNS labels.
        let rp_id = self.rp_id.to_ascii_lowercase();
        let valid_rp = self.rp_id == rp_id
            && rp_id.parse::<IpAddr>().is_err()
            && is_dns_name(&rp_id)
            && psl::domain_str(&rp_id).is_some()
            && (rp_id == server_host || server_host.ends_with(&format!(".{rp_id}")));
        if !valid_rp {
            return Err(ConfigError::Invalid("rp_id must be a lowercase registrable DNS name at or under the server hostname"));
        }
        if self.allowed_origins.is_empty() {
            return Err(ConfigError::Invalid("allowed_origins must contain exactly the server origin"));
        }
        let mut origins = Vec::with_capacity(self.allowed_origins.len());
        for entry in &self.allowed_origins {
            origins.push(canonical_https_origin(entry, "allowed_origins entries must be canonical HTTPS origins")?.0);
        }
        if origins.len() != 1 || origins[0] != server_origin {
            return Err(ConfigError::Invalid("allowed_origins must contain exactly the server origin"));
        }
        let bind: SocketAddr = self.bind_address.parse().map_err(|_| ConfigError::Invalid("bind_address is not a literal IP and port"))?;
        let needs_override = bind_requires_public_override(bind.ip());
        if needs_override && !public_bind_override {
            return Err(ConfigError::Invalid(
                "bind_address is a public, wildcard, multicast or link-local address; the audited public-bind override flag is required",
            ));
        }
        let staff_bind = self
            .staff_bind_address
            .as_deref()
            .map(|value| {
                let address: SocketAddr = value.parse().map_err(|_| ConfigError::Invalid("staff_bind_address is not a literal IP and port"))?;
                if !address.ip().is_loopback() || !bind.ip().is_loopback() {
                    return Err(ConfigError::Invalid("staff and full listeners must both bind loopback"));
                }
                if address == bind && address.port() != 0 {
                    return Err(ConfigError::Invalid("staff and full listeners must be distinct"));
                }
                Ok(address)
            })
            .transpose()?;
        if self.staff_proxy.is_some() && staff_bind.is_none() {
            return Err(ConfigError::Invalid("staff_proxy requires staff_bind_address"));
        }
        match (&self.tls, &self.private_tls) {
            (Tls::ReverseProxy, None) => {}
            (Tls::PrivateFirm, Some(tls))
                if staff_bind.is_some()
                    && bind.ip().is_loopback()
                    && Path::new(&tls.certificate).is_absolute()
                    && Path::new(&tls.ca).is_absolute()
                    && Path::new(&tls.key).is_absolute() => {}
            _ => {
                return Err(ConfigError::Invalid("private firm TLS requires separate loopback listeners and absolute certificate, CA and key paths"));
            }
        }
        if !Path::new(&self.data_directory).is_absolute() {
            return Err(ConfigError::Invalid("data_directory must be an absolute path"));
        }
        match (&self.email_delivery, &self.mail_file) {
            (None, None) => return Err(ConfigError::Malformed(serde::de::Error::missing_field("email_delivery"))),
            (Some(_), Some(_)) => return Err(ConfigError::Invalid("set email_delivery or mail_file, not both")),
            _ => {}
        }
        if let Some(EmailSetting::Delivery(delivery)) = &self.email_delivery {
            delivery.validate().map_err(|error| match error {
                linchpin_sendmail::MailConfigError::RelativeExecutable => ConfigError::Invalid("email_delivery.executable must be an absolute path"),
                error => ConfigError::Invalid(error.reason()),
            })?;
        }
        Ok(ValidatedConfig {
            config: self,
            bind,
            staff_bind,
            // Reaching here with a flagged bind proves the flag was supplied.
            public_bind_override: needs_override,
        })
    }
}

fn optional_private_tls<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<PrivateTls>, D::Error> {
    PrivateTls::deserialize(deserializer).map(Some)
}

// An omitted field disables the listener; explicit null is not an opt-in.
fn optional_address<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

// Explicit null is not a mail setting.
fn optional_email<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<EmailSetting>, D::Error> {
    EmailSetting::deserialize(deserializer).map(Some)
}

/// Returns the canonical HTTPS origin (`https://host[:port]`, default port
/// elided) and the lowercased DNS hostname of a strictly formed origin value.
/// Rejects non-HTTPS schemes, IP hosts, userinfo, query strings, fragments
/// and any path beyond the root.
fn canonical_https_origin(value: &str, reason: &'static str) -> Result<(String, String), ConfigError> {
    let Ok(parsed) = Url::parse(value) else {
        return Err(ConfigError::Invalid(reason));
    };
    let Some(Host::Domain(host)) = parsed.host() else {
        return Err(ConfigError::Invalid(reason));
    };
    let strict = parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && parsed.path() == "/"
        && value == parsed.origin().ascii_serialization()
        && is_dns_name(host);
    if !strict {
        return Err(ConfigError::Invalid(reason));
    }
    Ok((parsed.origin().ascii_serialization(), host.to_ascii_lowercase()))
}

/// A lowercase DNS name: 1–253 bytes of ASCII, labels of 1–63 alphanumeric or
/// hyphen characters, no leading or trailing hyphen, no empty labels (which
/// also rejects a trailing dot).
fn is_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// True when the bind address is outside the always-permitted private set:
/// loopback, RFC1918, IPv6 ULA (fc00::/7) and the Tailscale CGNAT range
/// (100.64.0.0/10) are permitted; unspecified (wildcard), multicast,
/// link-local and public addresses require the audited override flag.
fn bind_requires_public_override(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
            !(v4.is_loopback() || v4.is_private() || cgnat)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return bind_requires_public_override(IpAddr::V4(v4));
            }
            let ula = (v6.segments()[0] & 0xfe00) == 0xfc00;
            !(v6.is_loopback() || ula)
        }
    }
}
