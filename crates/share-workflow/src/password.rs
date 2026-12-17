//! Generated passwords for read-once shares (spec §9.4): 80 bits, easy to read aloud or type
//! on a phone. The alphabet is Crockford's base32 symbol set in lower case: it leaves out `i`,
//! `l`, `o` and `u`, so no two symbols look alike. Lower case avoids the shift key on phones;
//! the viewer turns off auto-capitalisation for the password field.

use crate::keys::Password;
use crate::{RandomSource, Result};

/// 32 symbols, so each carries 5 bits.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// 16 symbols × 5 bits = 80 bits.
const SYMBOLS: usize = 16;

/// A new password, shown in groups of four: `7kq4-m2xd-9prt-wc3h`. The hyphens are part of the password.
pub fn generate(rng: RandomSource<'_>) -> Result<Password> {
    let mut raw = [0u8; SYMBOLS];
    rng(&mut raw)?;
    let mut text = String::with_capacity(SYMBOLS + SYMBOLS / 4);
    for (k, byte) in raw.iter().enumerate() {
        if k > 0 && k % 4 == 0 {
            text.push('-');
        }
        // 256 is a multiple of 32, so taking the low 5 bits keeps every symbol equally likely.
        text.push(char::from(ALPHABET[usize::from(byte & 31)]));
    }
    Password::new(&text)
}

/// Bits of entropy in a generated password.
pub const ENTROPY_BITS: u32 = (SYMBOLS as u32) * 5;
