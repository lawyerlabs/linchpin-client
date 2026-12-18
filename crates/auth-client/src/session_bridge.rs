//! Server-side session-to-delegated-token bridge for the staff browser PWA
//! (ADR 0014, #275).  `linchpin-web` holds a service credential and calls
//! [`SessionBridge::exchange`] once per inbound browser request.

use crate::{
    Error, Result, Secret,
    transport::{Delegated, MailStatus, Server, SessionDelegated, TlsMode, Transport, Trust},
};

/// Authenticated Sign session subject; never forward this profile to a browser.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignProfile {
    pub display_name: String,
    pub email: String,
}

/// A stateless, thread-safe client for `POST /internal/v1/session/delegate`.
/// Create once at startup; share via `Arc`.
pub struct SessionBridge {
    transport: Transport,
    credential: Secret,
    audience: String,
    expected_installation: String,
}

impl SessionBridge {
    /// Construct from a validated Auth server URL, TLS trust, the service
    /// credential file content, the expected audience, and the Auth
    /// installation ID (`lpa_…`) this deployment is bound to.
    pub fn new(
        server: Server,
        trust: &Trust,
        credential: Secret,
        audience: impl Into<String>,
        expected_installation: impl Into<String>,
    ) -> Result<Self> {
        let transport = Transport::new(server, trust)?;
        Ok(Self { transport, credential, audience: audience.into(), expected_installation: expected_installation.into() })
    }

    /// Exchange a live browser session token for a delegated token.
    ///
    /// Returns `Err(Error::Rejected)` when the session is unknown, expired, or
    /// revoked.  Returns `Err(Error::Unavailable)` on network or protocol
    /// errors.  The session token is zeroed after the call.
    pub fn exchange(&self, session_token: Secret) -> Result<Delegated> {
        let (delegated, _, _, _) = self.exchange_inner(session_token)?;
        Ok(delegated)
    }

    /// As [`SessionBridge::exchange`], also returning the validated Auth user ID
    /// (32 lowercase hex, `ids::random_id()` on the server).
    pub fn exchange_with_user(&self, session_token: Secret) -> Result<(Delegated, String)> {
        let (delegated, user, _, _) = self.exchange_inner(session_token)?;
        Ok((delegated, user))
    }

    /// As [`SessionBridge::exchange`], also returning the user ID and whether
    /// the user holds the administrator role at delegation time.
    pub fn exchange_identity(&self, session_token: Secret) -> Result<(String, bool)> {
        let (_, user, _, is_admin) = self.exchange_inner(session_token)?;
        Ok((user, is_admin))
    }

    /// Exchange a Sign staff session, requiring its validated subject profile.
    pub fn exchange_sign_profile(&self, session_token: Secret) -> Result<(Delegated, String, SignProfile)> {
        if self.audience != "linchpin:sign:staff" {
            return Err(Error::Protocol);
        }
        let (delegated, user, profile, _) = self.exchange_inner(session_token)?;
        Ok((delegated, user, profile.ok_or(Error::Protocol)?))
    }

    /// Read the Auth TLS mode for this deployment. Returns `Err(Error::Protocol)`
    /// when the reply names another installation.
    pub fn tls_mode(&self) -> Result<TlsMode> {
        validate_tls_mode(self.transport.tls_mode(&self.credential, &self.audience)?, &self.expected_installation)
    }

    /// Read aggregate login-code mail delivery outcomes from the Auth service.
    /// Requires the same audience-bound service credential as `tls_mode`.
    pub fn mail_status(&self) -> Result<MailStatus> {
        self.transport.mail_status(&self.credential, &self.audience)
    }

    fn exchange_inner(&self, session_token: Secret) -> Result<(Delegated, String, Option<SignProfile>, bool)> {
        let d = self.transport.session_delegate(&self.credential, &session_token, &self.audience)?;
        validate_reply(d, &self.audience, &self.expected_installation)
    }
}

fn validate_tls_mode(mode: TlsMode, expected_installation: &str) -> Result<TlsMode> {
    if mode.auth_installation_id != expected_installation || !matches!(mode.tls.as_str(), "reverse_proxy" | "private_firm") {
        return Err(Error::Protocol);
    }
    Ok(mode)
}

fn validate_reply(d: SessionDelegated, audience: &str, expected_installation: &str) -> Result<(Delegated, String, Option<SignProfile>, bool)> {
    if d.auth_installation_id != expected_installation || d.audience != audience || !is_user_id(&d.user_id) {
        return Err(Error::Protocol);
    }
    if let Some(profile) = &d.sign_profile
        && (audience != "linchpin:sign:staff" || !valid_sign_profile(&profile.display_name, &profile.email))
    {
        return Err(Error::Protocol);
    }
    let delegated = Delegated { token: d.token, audience: d.audience, auth_installation_id: d.auth_installation_id, expires_at: d.expires_at };
    Ok((delegated, d.user_id, d.sign_profile, d.is_admin))
}

fn valid_sign_profile(name: &str, email: &str) -> bool {
    if name.trim() != name
        || name.is_empty()
        || name.len() > 128
        || name.chars().any(char::is_control)
        || email.len() > 254
        || !email.is_ascii()
        || email.bytes().any(|b| b.is_ascii_uppercase())
    {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else { return false };
    !local.is_empty()
        && !local.starts_with(['-', '.'])
        && !local.ends_with('.')
        && !local.contains("..")
        && local.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._+-".contains(&b))
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub(crate) fn is_user_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::{is_user_id, valid_sign_profile, validate_reply, validate_tls_mode};
    use crate::{
        Error,
        transport::{SessionDelegated, TlsMode},
    };

    fn mode(tls: &str, installation: &str) -> TlsMode {
        TlsMode { tls: tls.into(), auth_installation_id: installation.into() }
    }

    #[test]
    fn tls_mode_accepts_only_known_modes_for_the_bound_installation() {
        for tls in ["reverse_proxy", "private_firm"] {
            assert!(validate_tls_mode(mode(tls, "lpa_synthetic"), "lpa_synthetic").is_ok(), "{tls}");
        }
        for tls in ["public", "", "Private_Firm", "reverse_proxy "] {
            assert!(matches!(validate_tls_mode(mode(tls, "lpa_synthetic"), "lpa_synthetic"), Err(Error::Protocol)), "{tls:?}");
        }
    }

    #[test]
    fn tls_mode_rejects_another_installation() {
        assert!(matches!(validate_tls_mode(mode("reverse_proxy", "lpa_other"), "lpa_synthetic"), Err(Error::Protocol)));
        assert!(matches!(validate_tls_mode(mode("private_firm", ""), "lpa_synthetic"), Err(Error::Protocol)));
    }

    #[test]
    fn delegation_response_keeps_legacy_compatibility_and_validates_optional_profile() {
        let base = serde_json::json!({
            "delegated_token": "synthetic", "audience": "linchpin:sign:staff",
            "auth_installation_id": "lpa_synthetic", "expires_at": 1, "user_id": "a".repeat(32)
        });
        let parse = |value| serde_json::from_value::<SessionDelegated>(value).unwrap();
        let (_, _, profile, is_admin) = validate_reply(parse(base.clone()), "linchpin:sign:staff", "lpa_synthetic").unwrap();
        assert!(profile.is_none());
        assert!(!is_admin);
        let mut with_profile = base.clone();
        with_profile["sign_profile"] = serde_json::json!({"display_name": "Synthetic", "email": "user@example.invalid"});
        let (_, _, profile, _) = validate_reply(parse(with_profile.clone()), "linchpin:sign:staff", "lpa_synthetic").unwrap();
        assert_eq!(profile.unwrap().email, "user@example.invalid");
        with_profile["sign_profile"]["email"] = serde_json::json!("user@example.invalid\r\nBcc:x");
        assert!(validate_reply(parse(with_profile), "linchpin:sign:staff", "lpa_synthetic").is_err());
        let mut share = base.clone();
        share["audience"] = serde_json::json!("linchpin:share:staff");
        share["sign_profile"] = serde_json::json!({"display_name": "Synthetic", "email": "user@example.invalid"});
        assert!(validate_reply(parse(share), "linchpin:share:staff", "lpa_synthetic").is_err());
        // is_admin defaults false for older servers.
        let mut admin = base;
        admin["is_admin"] = serde_json::json!(true);
        let (_, _, _, is_admin) = validate_reply(parse(admin), "linchpin:sign:staff", "lpa_synthetic").unwrap();
        assert!(is_admin);
    }

    #[test]
    fn sign_profile_rejects_header_injection_and_invalid_mailboxes() {
        assert!(valid_sign_profile("Synthetic User", "user@example.invalid"));
        for (name, email) in [
            ("", "user@example.invalid"),
            ("A\nB", "user@example.invalid"),
            ("A", "user@example.invalid\r\nBcc:x"),
            ("A", "bad<addr>@example.invalid"),
            ("A", "user@@example.invalid"),
            ("A", "User@example.invalid"),
        ] {
            assert!(!valid_sign_profile(name, email));
        }
    }

    #[test]
    fn accepts_server_user_id_shape_only() {
        assert!(is_user_id(&"0a".repeat(16)));
        assert!(!is_user_id(""));
        assert!(!is_user_id(&"0A".repeat(16)));
        assert!(!is_user_id(&"0".repeat(31)));
        assert!(!is_user_id(&"g".repeat(32)));
    }
}
