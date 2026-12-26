//! The firm mail setting: a delivery, or the explicit word `"disabled"`. Auth
//! and the application can read the same private file (ADR 0023).

use std::path::Path;

use crate::{MailConfigError, MailDelivery, read_private};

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
}
