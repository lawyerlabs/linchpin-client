//! The share link (share-v1 §1.8): `https://<host>/s/<share_id>#1.<base key>`.

use crate::keys::{BaseKey, ShareId};
use crate::{Error, Result};

/// A parsed link. The base key is wiped on drop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The origin, such as `https://share.example.com`, with no trailing slash.
    pub origin: String,
    pub id: ShareId,
    pub key: BaseKey,
}

impl Link {
    /// Formats the link. `origin` must be an `https://` origin, or `http://` on a loopback
    /// address for tests.
    pub fn format(&self) -> String {
        format!("{}/s/{}#1.{}", self.origin.trim_end_matches('/'), self.id.encode(), self.key.encode())
    }

    /// Parses a link. Only envelope version 1 is accepted.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let (before, fragment) = text.split_once('#').ok_or(Error::InvalidLink)?;
        let key_text = fragment.strip_prefix("1.").ok_or(Error::InvalidLink)?;
        let key = BaseKey::parse(key_text)?;
        let (origin, id_text) = before.rsplit_once("/s/").ok_or(Error::InvalidLink)?;
        if id_text.contains(['/', '?']) || !is_allowed_origin(origin) {
            return Err(Error::InvalidLink);
        }
        let id = ShareId::parse(id_text)?;
        Ok(Self { origin: origin.to_owned(), id, key })
    }
}

fn is_allowed_origin(origin: &str) -> bool {
    if let Some(host) = origin.strip_prefix("https://") {
        return !host.is_empty() && !host.contains(['/', '?', '#', '@']);
    }
    origin
        .strip_prefix("http://")
        .is_some_and(|host| host == "127.0.0.1" || host.starts_with("127.0.0.1:") || host == "[::1]" || host.starts_with("[::1]:"))
}
