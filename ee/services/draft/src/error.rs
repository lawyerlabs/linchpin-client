use std::fmt;

use crate::ids::Id;

/// Store errors. `Refused` carries the stable code and the `at` from
/// `draft-document` (a tag, key or slug, never document text); Display
/// prints the code only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Conflict,
    NotFound,
    Refused {
        code: &'static str,
        at: String,
    },
    Damaged,
    Unavailable,
    /// The key file is absent while records, contents or audit files exist.
    KeyMissing,
    /// The key exists but a state subdirectory does not: a partial copy or a missing mount.
    StateIncomplete,
    /// The write of this record may have landed but durability is unconfirmed.
    /// The id lets the caller of a create find the record.
    Unconfirmed(Id),
}

impl Error {
    pub(crate) fn refused(code: &'static str) -> Self {
        Error::Refused { code, at: "file".to_owned() }
    }
    pub(crate) fn refused_at(code: &'static str, at: String) -> Self {
        Error::Refused { code, at }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict => f.write_str("revision conflict"),
            Self::NotFound => f.write_str("not found"),
            Self::Refused { code, .. } => write!(f, "refused: {code}"),
            Self::Damaged => f.write_str("record damaged"),
            Self::Unavailable => f.write_str("store unavailable"),
            Self::KeyMissing => f.write_str("key missing"),
            Self::StateIncomplete => f.write_str("state directory incomplete"),
            Self::Unconfirmed(_) => f.write_str("write unconfirmed"),
        }
    }
}
impl std::error::Error for Error {}
