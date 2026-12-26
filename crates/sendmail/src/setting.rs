//! The firm mail setting: a delivery, or the explicit word `"disabled"`. Auth
//! and the application can read the same private file (ADR 0023).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{
    MAX_LARGE_MESSAGE_BYTES, MAX_MESSAGE_BYTES, MailConfigError, MailDelivery, MailError, MailTransport, SENDMAIL_TIMEOUT, SIGN_MAIL_TIMEOUT,
    read_private,
};

/// A transport, or the explicit word `"disabled"`.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
pub enum MailSetting {
    Off(OffWord),
    Delivery(MailDelivery),
}

/// The only accepted word in place of a transport.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffWord {
    Disabled,
}

impl MailSetting {
    /// Reads and checks the shared setting. The file has the same privacy rules
    /// as the password file. The password file itself is not read here.
    pub fn load(path: &Path) -> Result<Self, MailConfigError> {
        if !path.is_absolute() {
            return Err(MailConfigError::RelativeSettingFile);
        }
        let bytes = read_private(path).map_err(|_| MailConfigError::SettingFile)?;
        let setting: Self = serde_json::from_slice(&bytes).map_err(|_| MailConfigError::SettingFile)?;
        if let Self::Delivery(delivery) = &setting {
            delivery.validate()?;
        }
        Ok(setting)
    }

    /// The delivery, or `None` when mail is off.
    pub fn into_delivery(self) -> Option<MailDelivery> {
        match self {
            Self::Off(_) => None,
            Self::Delivery(delivery) => Some(delivery),
        }
    }
}

/// Where a service finds the firm mail setting.
#[derive(Debug, Clone)]
pub enum MailSource {
    /// The shared `mail_file`.
    File(PathBuf),
    /// The earlier form: the setting is in the configuration of the service.
    Fixed(MailSetting),
}

/// The transport that follows the setting: it reads the setting and the password
/// for each message, so a change needs no restart. If a read fails, the message
/// fails; an earlier server or password is never used.
#[derive(Debug, Clone)]
pub struct FirmMail {
    source: MailSource,
    timeout: Duration,
    max_bytes: usize,
}

impl FirmMail {
    /// The Auth limits: [`SENDMAIL_TIMEOUT`] and small messages only.
    pub fn auth(source: MailSource) -> Self {
        Self { source, timeout: SENDMAIL_TIMEOUT, max_bytes: MAX_MESSAGE_BYTES }
    }

    /// The Sign limits: [`SIGN_MAIL_TIMEOUT`] and [`MAX_LARGE_MESSAGE_BYTES`].
    pub fn sign(source: MailSource) -> Self {
        Self { source, timeout: SIGN_MAIL_TIMEOUT, max_bytes: MAX_LARGE_MESSAGE_BYTES }
    }

    /// The setting as it is now.
    pub fn setting(&self) -> Result<MailSetting, MailConfigError> {
        match &self.source {
            MailSource::File(path) => MailSetting::load(path),
            MailSource::Fixed(setting) => Ok(setting.clone()),
        }
    }

    /// The transport for one message, or `None` when mail is off. Call it at the
    /// start of a service, so that an unusable setting refuses the start.
    pub fn open(&self) -> Result<Option<Box<dyn MailTransport>>, MailConfigError> {
        self.read(|delivery| delivery.build(self.timeout, self.max_bytes))
    }

    /// A change replaces the setting and then removes the earlier password file.
    /// If that occurs between the two reads, one more read finds the new pair.
    fn read<T>(&self, use_delivery: impl Fn(&MailDelivery) -> Result<T, MailConfigError>) -> Result<Option<T>, MailConfigError> {
        let once = || self.setting()?.into_delivery().map(|delivery| use_delivery(&delivery)).transpose();
        match once() {
            Err(MailConfigError::PasswordFile) => once(),
            result => result,
        }
    }
}

impl MailTransport for FirmMail {
    fn deliver(&self, recipient: &str, message: &str) -> Result<(), MailError> {
        match self.open() {
            Ok(Some(transport)) => transport.deliver(recipient, message),
            Ok(None) | Err(_) => Err(MailError::Failed),
        }
    }

    fn is_on(&self) -> bool {
        matches!(self.read(MailDelivery::check_password), Ok(Some(())))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn only_a_private_file_with_a_known_setting_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.json");
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            MailSetting::load(&path).map(MailSetting::into_delivery)
        };
        assert!(matches!(load("\"disabled\""), Ok(None)));
        assert!(matches!(load(r#"{"executable":"/usr/sbin/sendmail"}"#), Ok(Some(MailDelivery::Executable(_)))));
        assert_eq!(load(r#"{"executable":"sendmail"}"#).err(), Some(MailConfigError::RelativeExecutable));
        // A mistake must not turn mail off.
        for text in ["", "null", "false", "\"\"", "\"off\"", "{}", r#"{"smtp":{"password":"no"}}"#] {
            assert_eq!(load(text).err(), Some(MailConfigError::SettingFile), "{text}");
        }

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(MailSetting::load(&path).err(), Some(MailConfigError::SettingFile));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(MailSetting::load(&path).err(), Some(MailConfigError::SettingFile));
        assert_eq!(MailSetting::load(Path::new("mail.json")).err(), Some(MailConfigError::RelativeSettingFile));
    }
    fn write_private(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn a_password_file_that_goes_away_between_the_reads_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.json");
        let setting = |password: &str| {
            let password = dir.path().join(password);
            serde_json::json!({ "smtp": { "host": "localhost", "port": 25, "tls": "plain", "from": "a@example.invalid", "username": "u", "password_file": password } })
                .to_string()
        };
        write_private(&path, &setting("old"));
        write_private(&dir.path().join("new"), "synthetic");
        let mail = FirmMail::auth(MailSource::File(path.clone()));
        let reads = std::cell::Cell::new(0);
        let changed = mail.read(|delivery| {
            reads.set(reads.get() + 1);
            // The first read has the earlier setting; its password is already gone.
            write_private(&path, &setting("new"));
            delivery.check_password()
        });
        assert_eq!((changed, reads.get()), (Ok(Some(())), 2));

        // A password that stays away is an error after two reads.
        std::fs::remove_file(dir.path().join("new")).unwrap();
        assert_eq!(mail.open().err(), Some(MailConfigError::PasswordFile));
        assert!(!mail.is_on());
    }
}
