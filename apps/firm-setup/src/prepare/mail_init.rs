//! Real firm-owner mail for the staff pilot (T04a): owner identity, the firm
//! SMTP setting, an owner-only password file, and a confirmation message
//! delivered through an injected [`MailTransport`].
//!
//! Validation, the password file and `send_confirmation` are pure and
//! network-free: the pilot supplies the transport, tests supply a `FakeSink`,
//! and the composition follows the auth service's plain-text house style
//! (`services/auth/src/mail.rs`) rather than `Multipart`, which requires an
//! attachment this message does not have. [`confirm`] builds the real SMTP
//! transport, and is the only function here that touches the network.

use std::path::Path;

use linchpin_sendmail::{MailConfigError, MailDelivery, MailError, MailTransport, SENDMAIL_TIMEOUT, SmtpConfig, recipient};

/// The pilot's synthetic fixture owner. A production build refuses it.
pub const FIXTURE_OWNER_EMAIL: &str = "admin@example.invalid";
pub const FIXTURE_OWNER_NAME: &str = "Synthetic Admin";

/// Whether this build is the production trust mode. Synthetic owner input and an
/// incomplete SMTP setting are refused only here; the pilot and test builds keep
/// their synthetic paths working.
pub const PRODUCTION: bool = cfg!(feature = "production");

/// The firm owner: the human who receives the confirmation message and owns the
/// enrolled administrator account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub email: String,
    pub display_name: String,
}

/// Why owner, SMTP or password-file input cannot be used. Fixed phrases; no
/// variant quotes the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailInitError {
    /// The owner email is not a single plain mailbox.
    OwnerEmail,
    /// The display name is empty, too long or carries a control character.
    OwnerName,
    /// A production build refuses a synthetic (`.example.invalid`) owner.
    SyntheticOwner,
    /// A production build requires an SMTP setting.
    SmtpMissing,
    /// The SMTP setting is unusable; carries the reason.
    Smtp(MailConfigError),
    /// The deployment-provided owner mail (the `LINCHPIN_OWNER_MAIL` value) is
    /// malformed, or absent where a production build requires it.
    OwnerMailInput,
    /// The confirmation could not be delivered by the SMTP transport.
    Delivery(MailError),
    /// The password file could not be written owner-only.
    PasswordFile,
    /// The password file already holds a different password than this run
    /// supplied. It is preserved and neither value is echoed.
    PasswordFileMismatch,
}

impl MailInitError {
    /// A fixed operator-facing phrase for the launcher. Never quotes the owner,
    /// the password or its path.
    pub fn recovery(self) -> &'static str {
        match self {
            Self::OwnerEmail => "The firm owner email must be a single plain mailbox address.",
            Self::OwnerName => "The firm owner display name must be non-empty and free of control characters.",
            Self::SyntheticOwner => "A production build refuses the synthetic fixture owner; set the firm's real owner.",
            Self::SmtpMissing => "A production build requires the firm SMTP setting.",
            Self::Smtp(reason) => reason.reason(),
            Self::OwnerMailInput => "The Linchpin owner mail setting is missing or malformed.",
            Self::Delivery(MailError::Failed) => "The owner confirmation could not be delivered; check the SMTP setting and retry.",
            Self::Delivery(MailError::Timeout) => {
                "The owner confirmation timed out; its delivery is uncertain, so check the mailbox before retrying."
            }
            Self::PasswordFile => "The SMTP password file is not usable: it must be a private file of this user.",
            Self::PasswordFileMismatch => "The SMTP password file already holds a different password; resolve it before retrying.",
        }
    }
}

/// Validates the owner email with the mail boundary's own policy and bounds the
/// display name to one header-safe field. The email is normalized (lowercase).
pub fn owner(email: &str, display_name: &str) -> Result<Owner, MailInitError> {
    let email = recipient(email).map_err(|_| MailInitError::OwnerEmail)?;
    if display_name.is_empty() || display_name.len() > 200 || display_name.chars().any(char::is_control) {
        return Err(MailInitError::OwnerName);
    }
    Ok(Owner { email, display_name: display_name.to_owned() })
}

/// A synthetic address is one under the reserved `example.invalid` domain, which
/// RFC 2606 reserves and so can never be delivered.
pub fn is_synthetic(email: &str) -> bool {
    email.rsplit_once('@').is_some_and(|(_, domain)| {
        let domain = domain.to_ascii_lowercase();
        domain == "example.invalid" || domain.ends_with(".example.invalid")
    })
}

/// Fails closed on input a production build must not accept: a synthetic owner,
/// or a missing or incomplete SMTP setting. A pilot or test build accepts both,
/// so its synthetic paths keep working.
pub fn production_gate(owner: &Owner, smtp: Option<&SmtpConfig>) -> Result<(), MailInitError> {
    if !PRODUCTION {
        return Ok(());
    }
    if is_synthetic(&owner.email) || owner.display_name == FIXTURE_OWNER_NAME {
        return Err(MailInitError::SyntheticOwner);
    }
    smtp.ok_or(MailInitError::SmtpMissing)?.validate().map_err(MailInitError::Smtp)
}

/// Writes the SMTP password to its dedicated file, owner-only from creation
/// (unix mode `0600`; on Windows the craft-libs owner-only creation call), before
/// any secret byte is written. The file is created new; an interrupted run may
/// have written it already, so an existing file holding exactly this password is
/// adopted, while one holding anything else fails closed and is preserved. The
/// setting, the journal and the logs carry only the path.
pub fn write_password_file(path: &Path, password: &str) -> Result<(), MailInitError> {
    if password.is_empty() || password.chars().any(char::is_control) {
        return Err(MailInitError::PasswordFile);
    }
    match write_private_new(path, password.as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => adopt_existing(path, password),
        Err(_) => Err(MailInitError::PasswordFile),
    }
}

/// An interrupted run may have written the file before it stopped. Adopt it when
/// it holds exactly the password this run supplies; anything else — a different
/// password, an unreadable file or one that is not private — fails closed and
/// leaves the file untouched.
/// The comparison is not constant-time, but the file is owner-only and neither
/// value is echoed, so the timing channel is unreachable by another user.
fn adopt_existing(path: &Path, password: &str) -> Result<(), MailInitError> {
    match linchpin_sendmail::read_private(path) {
        Ok(existing) if existing.as_slice() == password.as_bytes() => Ok(()),
        Ok(_) => Err(MailInitError::PasswordFileMismatch),
        Err(_) => Err(MailInitError::PasswordFile),
    }
}

#[cfg(unix)]
fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

/// Windows has no creation-mode: the craft-libs helper sets the private
/// descriptor in the creation call and writes through that unshared handle, so
/// the file is never briefly readable by other users.
#[cfg(windows)]
fn write_private_new(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use craft_platform::owner_only;
    owner_only::create_private_file(path, &owner_only::current_user_sid()?, contents)
}

#[cfg(not(any(unix, windows)))]
fn write_private_new(_path: &Path, _contents: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "owner-only file storage is unavailable on this platform"))
}

/// Composes and delivers the firm-owner confirmation through the injected
/// transport. The caller supplies the transport; this module never touches the
/// network. A caller that needs to abort on failure (before creating the admin
/// account) must check the result and stop — never continue past an `Err`.
pub fn send_confirmation(transport: &dyn MailTransport, owner: &Owner) -> Result<(), MailError> {
    transport.deliver(&owner.email, &confirmation_message(owner)?)
}

/// The confirmation message. Lines are LF-terminated (the local-MTA pipe
/// convention) and there is no `From` header: the sendmail configuration owns
/// the sender identity. The display name is bounded and control-free, so it is
/// safe in the body.
fn confirmation_message(owner: &Owner) -> Result<String, MailError> {
    let to = recipient(&owner.email)?;
    Ok(format!(
        "To: {to}\nSubject: Firm setup confirmation\nContent-Type: text/plain; charset=utf-8\n\n\
         This message confirms that {to} will be the administrator account for the firm's\n\
         Linchpin deployment, under the display name \"{}\".\n\
         If you did not start this setup, contact your Linchpin administrator.\n",
        owner.display_name
    ))
}

/// The deployment-provided firm owner and SMTP relay, read once at the pilot
/// boundary from [`OWNER_MAIL_ENV`] as JSON, never from the UI or argv. The
/// password is deployment-time only: it is written to `smtp.password_file` and
/// never logged, journaled or returned.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provided {
    pub email: String,
    pub name: String,
    pub password: String,
    pub smtp: SmtpConfig,
}

/// Environment variable carrying [`Provided`] as JSON. Unset selects the
/// pilot's synthetic path; set but malformed is refused, never a silent
/// fallback to a fixture mailbox. Every child process spawned during a run
/// removes this variable (`env_remove`, or `env_clear` where already used);
/// same-user environment reads remain the documented shortcut window.
pub const OWNER_MAIL_ENV: &str = "LINCHPIN_OWNER_MAIL";

/// Reads [`Provided`] from the environment, if the deployment set it.
pub fn provided_from_env() -> Result<Option<Provided>, MailInitError> {
    match std::env::var(OWNER_MAIL_ENV) {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(MailInitError::OwnerMailInput),
        Ok(text) => provided_from_json(&text).map(Some),
    }
}

fn provided_from_json(text: &str) -> Result<Provided, MailInitError> {
    serde_json::from_str(text).map_err(|_| MailInitError::OwnerMailInput)
}

/// The full owner-mail preparation before the administrator account exists:
/// validate the owner, gate it for a production build, write or adopt the
/// password file, then send the confirmation — in that order. Returns the
/// validated owner for the Auth init arguments. Any failure returns `Err` and
/// nothing is created; the caller stops and never continues past it. Called
/// again on the resume path, where the existing file is adopted and the
/// confirmation is re-sent (a duplicate the operator accepts, because the admin
/// does not exist until Auth init succeeds).
pub fn write_and_confirm(provided: &Provided) -> Result<Owner, MailInitError> {
    let owner = owner(&provided.email, &provided.name)?;
    provided.smtp.validate().map_err(MailInitError::Smtp)?;
    production_gate(&owner, Some(&provided.smtp))?;
    if let Some(path) = provided.smtp.password_file.as_deref() {
        write_password_file(path, &provided.password)?;
    }
    confirm(provided, &owner)?;
    Ok(owner)
}

/// Builds the SMTP transport from the already-written password file and sends
/// the confirmation. Used on the resume path, where the interrupted fresh
/// attempt already wrote the file. Network-touching; the caller checks the
/// result.
pub fn confirm(provided: &Provided, owner: &Owner) -> Result<(), MailInitError> {
    let transport = MailDelivery::Smtp(provided.smtp.clone()).transport(SENDMAIL_TIMEOUT).map_err(MailInitError::Smtp)?;
    send_confirmation(transport.as_ref(), owner).map_err(MailInitError::Delivery)
}

#[cfg(test)]
mod tests {
    use super::*;
    use linchpin_sendmail::{FakeSink, SmtpTls};

    fn valid_smtp() -> SmtpConfig {
        SmtpConfig {
            host: "smtp.firm.test".into(),
            port: 587,
            tls: SmtpTls::Starttls,
            username: Some("mailer".into()),
            // Platform-native absolute path: a unix `/…` literal is relative on
            // Windows, where `validate()` rightly refuses it.
            password_file: Some(std::env::temp_dir().join("smtp-password")),
            from: "setup@firm.test".into(),
        }
    }

    #[test]
    fn owner_accepts_a_plain_mailbox_and_normalizes_it() {
        let owner = owner("Owner@Firm.Test", "Ada Owner").unwrap();
        assert_eq!(owner.email, "owner@firm.test");
        assert_eq!(owner.display_name, "Ada Owner");
    }

    #[test]
    fn owner_rejects_malformed_addresses_and_unsafe_names() {
        for bad in ["", "not-a-mailbox", "a@b@c", "Owner <owner@firm.test>", "owner@firm.test, x@firm.test"] {
            assert_eq!(owner(bad, "Ada"), Err(MailInitError::OwnerEmail), "accepted {bad:?}");
        }
        assert_eq!(owner("owner@firm.test", ""), Err(MailInitError::OwnerName));
        assert_eq!(owner("owner@firm.test", "line\nbreak"), Err(MailInitError::OwnerName));
        assert_eq!(owner("owner@firm.test", &"x".repeat(201)), Err(MailInitError::OwnerName));
    }

    #[test]
    fn reserved_example_invalid_is_synthetic() {
        assert!(is_synthetic("admin@example.invalid"));
        assert!(is_synthetic("staff@mail.example.invalid"));
        assert!(!is_synthetic("host.example.invalid@x"), "only the domain is judged, not the local part");
        assert!(!is_synthetic("owner@firm.test"));
        assert!(!is_synthetic("owner@notexample.invalid"));
    }

    #[test]
    fn password_file_is_owner_only_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("smtp-password");
        write_password_file(&path, "s3cret-value").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "s3cret-value");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(write_password_file(&path, "next"), Err(MailInitError::PasswordFileMismatch), "a different password is refused");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "s3cret-value", "the existing secret is preserved");
        assert_eq!(write_password_file(&dir.path().join("empty"), ""), Err(MailInitError::PasswordFile));
    }

    #[test]
    fn a_password_file_from_an_interrupted_attempt_is_adopted_on_match() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("smtp-password");
        write_password_file(&path, "s3cret-value").unwrap();
        // The same operator input from an earlier attempt is adopted, not refused.
        write_password_file(&path, "s3cret-value").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "s3cret-value");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_matching_password_file_that_is_not_private_is_not_adopted() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("smtp-password");
        write_password_file(&path, "s3cret-value").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(write_password_file(&path, "s3cret-value"), Err(MailInitError::PasswordFile));
    }

    #[test]
    fn write_and_confirm_refuses_a_mismatched_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("smtp-password");
        write_password_file(&path, "other").unwrap();
        let mut smtp = valid_smtp();
        smtp.password_file = Some(path.clone());
        let provided = Provided { email: "owner@firm.test".into(), name: "Ada Owner".into(), password: "s3cret-value".into(), smtp };
        assert_eq!(write_and_confirm(&provided).err(), Some(MailInitError::PasswordFileMismatch));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "other");
    }

    #[test]
    fn invalid_smtp_is_refused_before_the_password_file_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("smtp-password");
        let mut smtp = valid_smtp();
        smtp.port = 0;
        smtp.password_file = Some(path.clone());
        let provided = Provided { email: "owner@firm.test".into(), name: "Ada Owner".into(), password: "s3cret-value".into(), smtp };
        assert_eq!(write_and_confirm(&provided).err(), Some(MailInitError::Smtp(MailConfigError::Port)));
        assert!(!path.exists(), "validation must fail before any password file is written");
    }

    #[test]
    fn every_mail_init_error_has_a_fixed_recovery_phrase() {
        for error in [
            MailInitError::OwnerEmail,
            MailInitError::OwnerName,
            MailInitError::SyntheticOwner,
            MailInitError::SmtpMissing,
            MailInitError::Smtp(MailConfigError::Port),
            MailInitError::OwnerMailInput,
            MailInitError::Delivery(MailError::Failed),
            MailInitError::Delivery(MailError::Timeout),
            MailInitError::PasswordFile,
            MailInitError::PasswordFileMismatch,
        ] {
            assert!(!error.recovery().is_empty());
        }
    }

    #[test]
    fn confirmation_is_delivered_through_the_injected_transport() {
        let sink = FakeSink::new();
        let owner = owner("owner@firm.test", "Ada Owner").unwrap();
        send_confirmation(&sink, &owner).unwrap();
        let deliveries = sink.deliveries();
        let [(recipient, message)] = deliveries.as_slice() else {
            panic!("expected one delivery, got {deliveries:?}");
        };
        assert_eq!(recipient, "owner@firm.test");
        assert!(message.starts_with("To: owner@firm.test\nSubject: Firm setup confirmation\n"), "{message}");
        assert!(message.contains("Ada Owner"));
    }

    #[test]
    fn a_failing_transport_reports_failure_and_delivers_nothing() {
        let sink = FakeSink::failing(1, MailError::Failed);
        let owner = owner("owner@firm.test", "Ada Owner").unwrap();
        assert_eq!(send_confirmation(&sink, &owner), Err(MailError::Failed));
        assert!(sink.deliveries().is_empty(), "a failed confirmation must not record a delivery");
    }

    #[test]
    fn provided_json_parses_and_malformed_input_is_refused() {
        let good = r#"{"email":"owner@firm.test","name":"Ada Owner","password":"s3cret-value",
            "smtp":{"host":"smtp.firm.test","port":587,"tls":"starttls","from":"setup@firm.test"}}"#;
        let provided = provided_from_json(good).unwrap();
        assert_eq!(provided.email, "owner@firm.test");
        assert_eq!(provided.name, "Ada Owner");
        assert_eq!(provided.password, "s3cret-value");
        assert_eq!(provided.smtp.host, "smtp.firm.test");
        for bad in [
            "{}",
            "not json",
            r#"{"email":"a@b.test","name":"x","password":"p","smtp":{},"extra":1}"#,
            r#"{"email":"owner@firm.test","name":"Ada","password":"p","smtp":{"host":"h.test","port":587,"tls":"starttls","from":"s@f.test"},"password":"dup"}"#,
        ] {
            assert!(matches!(provided_from_json(bad), Err(MailInitError::OwnerMailInput)), "accepted {bad:?}");
        }
    }

    #[test]
    fn production_gate_refuses_synthetic_and_incomplete_input() {
        let synthetic = owner(FIXTURE_OWNER_EMAIL, "Ada Owner").unwrap();
        let real = owner("owner@firm.test", "Ada Owner").unwrap();
        let fixture_named = owner("owner@firm.test", FIXTURE_OWNER_NAME).unwrap();
        let mut incomplete = valid_smtp();
        incomplete.port = 0;

        if PRODUCTION {
            assert_eq!(production_gate(&synthetic, Some(&valid_smtp())), Err(MailInitError::SyntheticOwner));
            assert_eq!(production_gate(&fixture_named, Some(&valid_smtp())), Err(MailInitError::SyntheticOwner));
            assert_eq!(production_gate(&real, None), Err(MailInitError::SmtpMissing));
            assert_eq!(production_gate(&real, Some(&incomplete)), Err(MailInitError::Smtp(MailConfigError::Port)));
            assert_eq!(production_gate(&real, Some(&valid_smtp())), Ok(()));
        } else {
            // The pilot and test builds keep their synthetic paths working.
            assert_eq!(production_gate(&synthetic, None), Ok(()));
            assert_eq!(production_gate(&fixture_named, Some(&incomplete)), Ok(()));
        }
    }
}
