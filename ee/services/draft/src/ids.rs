//! Validated opaque ids: 32 lowercase hex characters, the same rule as
//! `sealed_store::check_id` and the member ids `services/auth` issues
//! (`random_id` = 16 random bytes, hex-encoded). An invalid id is NotFound
//! and is never written to the audit log.

use std::fmt;
use std::str::FromStr;

use linchpin_sealed_store as sealed;

use crate::Error;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id([u8; 32]);

impl Id {
    pub const SYSTEM: Id = Id(*b"00000000000000000000000000000000");
    pub fn as_str(&self) -> &str {
        // Always 32 lowercase hex digits by construction.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
    pub fn parse(s: &str) -> Result<Id, Error> {
        sealed::check_id(s).map_err(|_| Error::NotFound)?;
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(s.as_bytes());
        Ok(Id(bytes))
    }
    pub fn new() -> Result<Id, Error> {
        let s = sealed::new_id().map_err(|_| Error::Unavailable)?;
        Self::parse(&s)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.as_str())
    }
}
impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl FromStr for Id {
    type Err = Error;
    fn from_str(s: &str) -> Result<Id, Error> {
        Id::parse(s)
    }
}
impl serde::Serialize for Id {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        ser.serialize_str(self.as_str())
    }
}
impl<'de> serde::Deserialize<'de> for Id {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Id, D::Error> {
        let s = String::deserialize(de)?;
        Id::parse(&s).map_err(serde::de::Error::custom)
    }
}
