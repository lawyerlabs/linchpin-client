//! Random opaque identifiers, from the platform's random source (`getrandom`).

use crate::error::AuthError;

/// 128 bits of randomness, hex-encoded: 32 opaque characters per identifier.
const ID_BYTES: usize = 16;

/// A bearer token holds 256 bits, hex-encoded to 64 opaque characters.
const TOKEN_BYTES: usize = 32;

/// The login code space: 8 decimal digits.
const CODE_SPACE: u32 = 100_000_000;

const HEX: &[u8; 16] = b"0123456789abcdef";

/// Lowercase hex encoding, for opaque identifiers and digests.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Generates a fresh opaque identifier.
pub fn random_id() -> Result<String, AuthError> {
    random_hex(ID_BYTES)
}

/// Generates a fresh bearer token (or pre-auth CSRF value): 256 bits of
/// randomness, hex-encoded. Only its hash is ever stored.
pub fn random_token() -> Result<String, AuthError> {
    random_hex(TOKEN_BYTES)
}

/// Generates a login code: 8 decimal digits from CSPRNG, uniformly via
/// rejection sampling.
pub fn random_code() -> Result<String, AuthError> {
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|_| AuthError::Random)?;
        let draw = u32::from_be_bytes(bytes);
        // 2^32 = 42 * 10^8 + 94_967_296: rejecting the remainder keeps the
        // modulo uniform across the whole 8-digit space.
        if draw < 42 * CODE_SPACE {
            return Ok(format!("{:08}", draw % CODE_SPACE));
        }
    }
}

/// Generates the code of a mail server test: 6 decimal digits. The last digits of
/// a uniform login code are uniform.
pub fn random_mail_code() -> Result<String, AuthError> {
    Ok(random_code()?.split_off(2))
}

fn random_hex(bytes: usize) -> Result<String, AuthError> {
    let mut raw = vec![0u8; bytes];
    getrandom::fill(&mut raw).map_err(|_| AuthError::Random)?;
    Ok(hex(&raw))
}
