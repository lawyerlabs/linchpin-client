use std::fmt;

/// Why an operation failed. Messages never contain key material, proofs or file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The random source failed.
    Random,
    /// The password is empty.
    EmptyPassword,
    /// The header is not one this version accepts.
    InvalidHeader(&'static str),
    /// The manifest is malformed or breaks a limit.
    InvalidManifest(&'static str),
    /// The link is not a version-1 LinchpinShare link.
    InvalidLink,
    /// Decryption or authentication failed: wrong key, wrong password or tampered data.
    Decrypt,
    /// A ciphertext or plaintext length does not match the contract.
    Length,
    /// JSON is malformed, has unknown or duplicate fields, or misses a required field.
    Json(String),
    /// The share breaks a limit (size, file count, note size).
    Limit(&'static str),
    /// The operation is not allowed in the current workflow state.
    State(&'static str),
    /// Key derivation failed (invalid Argon2 parameters).
    Kdf,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Random => write!(f, "the random source failed"),
            Error::EmptyPassword => write!(f, "the password is empty"),
            Error::InvalidHeader(why) => write!(f, "invalid header: {why}"),
            Error::InvalidManifest(why) => write!(f, "invalid manifest: {why}"),
            Error::InvalidLink => write!(f, "not a valid Linchpin Share link"),
            Error::Decrypt => write!(f, "decryption failed: wrong key or password, or the data was changed"),
            Error::Length => write!(f, "a length does not match the contract"),
            Error::Json(why) => write!(f, "invalid JSON: {why}"),
            Error::Limit(why) => write!(f, "limit exceeded: {why}"),
            Error::State(why) => write!(f, "not allowed now: {why}"),
            Error::Kdf => write!(f, "key derivation failed"),
        }
    }
}

impl std::error::Error for Error {}
