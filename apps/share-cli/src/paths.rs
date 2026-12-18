//! Both native entry points use the bridge's credential-file location.

use std::path::PathBuf;

pub fn credential_path() -> Result<PathBuf, String> {
    linchpin_share_client::credentials::default_path().map_err(|_| "could not find the settings folder; set LINCHPIN_SHARE_CREDENTIALS".into())
}
