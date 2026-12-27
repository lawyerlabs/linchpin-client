//! The firm mail setting: a delivery, or the explicit word `"disabled"`. Auth
//! and the application can read the same private file (ADR 0023).

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(unix)]
use zeroize::Zeroizing;

use crate::{
    MAX_LARGE_MESSAGE_BYTES, MAX_MESSAGE_BYTES, MailConfigError, MailDelivery, MailError, MailTransport, SENDMAIL_TIMEOUT, SIGN_MAIL_TIMEOUT,
    read_private,
};
#[cfg(unix)]
use crate::{SmtpConfig, SmtpTls, smtp::SmtpTransport};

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

    /// The setting, if a person can change it in the browser: a shared file that
    /// holds an SMTP server or `"disabled"`. The server operator controls the rest.
    pub fn editable(&self) -> Option<MailSetting> {
        let MailSource::File(path) = &self.source else { return None };
        MailSetting::load(path).ok().filter(|setting| !matches!(setting, MailSetting::Delivery(MailDelivery::Executable(_))))
    }

    /// Checks a setting that a person entered. `config` has no `password_file`:
    /// the password stays in memory until [`MailChange::save`]. `id` makes the
    /// name of the new password file different from each earlier one.
    #[cfg(unix)]
    pub fn change(&self, mut config: SmtpConfig, password: Zeroizing<String>, id: &str) -> Result<MailChange, MailConfigError> {
        let (MailSource::File(path), Some(_)) = (&self.source, self.editable()) else { return Err(MailConfigError::SettingFile) };
        if config.tls == SmtpTls::Plain {
            return Err(MailConfigError::PlainNotLoopback);
        }
        if config.username.is_some() == password.is_empty() || password.chars().any(char::is_control) {
            return Err(MailConfigError::Credentials);
        }
        config.password_file = config.username.is_some().then(|| path.with_file_name(format!("{PASSWORD_PREFIX}{id}")));
        config.validate()?;
        Ok(MailChange { path: path.clone(), password: (!password.is_empty()).then_some(password), config })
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

#[cfg(unix)]
const PASSWORD_PREFIX: &str = "smtp-password-";

/// A checked setting that is not in use yet. Deliberately not `Debug`: it holds
/// the password.
#[cfg(unix)]
pub struct MailChange {
    path: PathBuf,
    config: SmtpConfig,
    password: Option<Zeroizing<String>>,
}

#[cfg(unix)]
impl MailChange {
    /// The new server, for the test message. It has the limits of Auth, and it
    /// never connects to this host or its link.
    pub fn transport(&self) -> Result<Box<dyn MailTransport>, MailConfigError> {
        Ok(Box::new(SmtpTransport::entered(&self.config, self.password.as_ref(), SENDMAIL_TIMEOUT, MAX_MESSAGE_BYTES)?))
    }

    pub fn host(&self) -> &str {
        &self.config.host
    }

    /// Puts the setting in use. The password file is written first and the
    /// setting is replaced in one operation, so after an interruption `mail.json`
    /// always names a complete password file.
    pub fn save(&self) -> std::io::Result<()> {
        let candidate = self.path.with_extension("json.candidate");
        let result = self.replace(&candidate);
        if result.is_err() {
            let _ = std::fs::remove_file(&candidate);
        }
        self.remove_unused_passwords();
        result
    }

    fn replace(&self, candidate: &Path) -> std::io::Result<()> {
        if let (Some(path), Some(password)) = (&self.config.password_file, &self.password) {
            write_private(path, password.as_bytes())?;
        }
        // An interrupted change can leave this file.
        match std::fs::remove_file(candidate) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        write_private(candidate, &serde_json::to_vec(&serde_json::json!({ "smtp": self.config }))?)?;
        let written = MailSetting::load(candidate).map_err(std::io::Error::other)?;
        // Setup on the server can remove a password file that no setting names yet.
        written.into_delivery().map_or(Ok(()), |delivery| delivery.check_password()).map_err(std::io::Error::other)?;
        std::fs::rename(candidate, &self.path)?;
        // The setting is in use now. A directory that cannot be synced does not undo that.
        if let Some(folder) = self.path.parent() {
            let _ = std::fs::File::open(folder).and_then(|folder| folder.sync_all());
        }
        Ok(())
    }

    /// Removes each password file of this folder that the setting does not name.
    /// A file with another name, or in another folder, belongs to the operator.
    fn remove_unused_passwords(&self) {
        let used = match MailSetting::load(&self.path) {
            Ok(MailSetting::Delivery(MailDelivery::Smtp(smtp))) => smtp.password_file,
            Ok(_) => None,
            Err(_) => return,
        };
        let Some(files) = self.path.parent().and_then(|folder| std::fs::read_dir(folder).ok()) else { return };
        for file in files.flatten() {
            if file.file_name().to_string_lossy().starts_with(PASSWORD_PREFIX) && used.as_ref() != Some(&file.path()) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

/// Writes a new file that only this user can read, and syncs it.
#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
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
        let _ = std::fs::remove_file(path);
        super::write_private(path, text.as_bytes()).unwrap();
    }

    fn entered(host: &str, username: Option<&str>) -> SmtpConfig {
        SmtpConfig {
            host: host.into(),
            port: 587,
            tls: SmtpTls::Starttls,
            username: username.map(Into::into),
            password_file: None,
            from: "new@example.invalid".into(),
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_saved_change_is_the_only_setting_and_password_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.json");
        let firm = FirmMail::auth(MailSource::File(path.clone()));
        write_private(&path, "\"disabled\"");
        // Files of an interrupted change, and one of the operator.
        for name in ["mail.json.candidate", "smtp-password-left", "relay-password"] {
            write_private(&dir.path().join(name), "earlier");
        }
        let save = |username, password: &str, id| {
            firm.change(entered("smtp.example.invalid", username), Zeroizing::new(password.into()), id).unwrap().save()
        };
        save(Some("auth"), "synthetic 1", "1").unwrap();
        assert_eq!(names(dir.path()), ["mail.json", "relay-password", "smtp-password-1"]);
        assert!(firm.is_on());
        assert_eq!(std::fs::read_to_string(dir.path().join("smtp-password-1")).unwrap(), "synthetic 1");
        assert!(!std::fs::read_to_string(&path).unwrap().contains("synthetic"));

        // The new password file cannot be made: the earlier setting stays complete.
        write_private(&dir.path().join("smtp-password-2"), "in the way");
        assert!(save(Some("auth"), "synthetic 2", "2").is_err());
        assert_eq!(names(dir.path()), ["mail.json", "relay-password", "smtp-password-1"]);
        assert!(firm.is_on());

        // A server without a user name needs no password file.
        save(None, "", "3").unwrap();
        assert_eq!(names(dir.path()), ["mail.json", "relay-password"]);
        assert!(firm.is_on());
    }

    #[test]
    fn a_change_refuses_plain_smtp_and_settings_of_the_operator() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.json");
        let firm = FirmMail::auth(MailSource::File(path.clone()));
        let change = |config, password: &str| firm.change(config, Zeroizing::new(password.into()), "1").err();
        write_private(&path, "\"disabled\"");
        assert_eq!(change(entered("smtp.example.invalid", Some("auth")), "synthetic"), None);
        assert_eq!(change(SmtpConfig { tls: SmtpTls::Plain, ..entered("localhost", None) }, ""), Some(MailConfigError::PlainNotLoopback));
        assert_eq!(change(entered("a b", None), ""), Some(MailConfigError::Host));
        // A user name and a password go together, and the password is one line.
        for (username, password) in [(Some("auth"), ""), (None, "synthetic"), (Some("auth"), "two\nlines"), (Some(""), "synthetic")] {
            assert_eq!(change(entered("smtp.example.invalid", username), password), Some(MailConfigError::Credentials));
        }
        write_private(&path, r#"{"executable":"/usr/sbin/sendmail"}"#);
        assert_eq!(change(entered("smtp.example.invalid", None), ""), Some(MailConfigError::SettingFile));
        let fixed = FirmMail::auth(MailSource::Fixed(MailSetting::Off(OffWord::Disabled)));
        assert!(fixed.editable().is_none());
        assert!(fixed.change(entered("smtp.example.invalid", None), Zeroizing::default(), "1").is_err());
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
