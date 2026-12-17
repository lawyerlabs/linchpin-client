//! STREAM over AES-256-GCM (share-v1 §1.5), after Hoang, Reyhanitabar, Rogaway and Vizár (2015).
//!
//! Each object has its own key, so the nonce prefix is zero. The nonce is 7 zero bytes, the
//! 32-bit big-endian chunk counter and a last-chunk flag. Associated data binds the share and
//! the object index, so chunks cannot move between objects or shares. The flag makes truncation
//! and extension detectable.

use crate::keys::{ObjectKey, ShareId};
use crate::{Error, Result};
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::Nonce;
use aes_gcm::aead::{Aead, KeyInit, Payload};

/// Plaintext bytes per chunk.
pub const CHUNK: usize = 65536;
/// Bytes the GCM tag adds to each chunk.
pub const TAG: usize = 16;
/// Ciphertext bytes of a full chunk.
pub const SEALED_CHUNK: usize = CHUNK + TAG;

/// Number of chunks for a plaintext of `len` bytes: at least one, so an empty object still
/// carries an authenticated last chunk.
pub fn chunk_count(len: u64) -> u64 {
    len.div_ceil(CHUNK as u64).max(1)
}

/// The exact ciphertext length of an object whose plaintext is `len` bytes.
pub fn sealed_len(len: u64) -> Option<u64> {
    len.checked_add(chunk_count(len).checked_mul(TAG as u64)?)
}

/// The plaintext length for a ciphertext of `sealed` bytes, if any plaintext has that exact
/// ciphertext length.
pub fn plain_len(sealed: u64) -> Option<u64> {
    let full = sealed / SEALED_CHUNK as u64;
    let rest = sealed % SEALED_CHUNK as u64;
    let len = match (full, rest) {
        (0, r) if r >= TAG as u64 => r - TAG as u64,
        (f, 0) if f > 0 => f * CHUNK as u64,
        (f, r) if r > TAG as u64 => f * CHUNK as u64 + (r - TAG as u64),
        _ => return None,
    };
    (sealed_len(len)? == sealed).then_some(len)
}

fn nonce(counter: u32, last: bool) -> Nonce<Aes256Gcm> {
    let mut n = [0u8; 12];
    n[7..11].copy_from_slice(&counter.to_be_bytes());
    n[11] = u8::from(last);
    Nonce::<Aes256Gcm>::from(n)
}

fn aad(id: &ShareId, index: u32) -> [u8; 31] {
    let mut a = [0u8; 31];
    a[..11].copy_from_slice(b"lp-share/v1");
    a[11..27].copy_from_slice(id.as_bytes());
    a[27..].copy_from_slice(&index.to_be_bytes());
    a
}

fn cipher(key: &ObjectKey) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key.0.as_ref()).map_err(|_| Error::Kdf)
}

/// Encrypts a whole object.
pub fn seal_object(key: &ObjectKey, id: &ShareId, index: u32, plaintext: &[u8]) -> Result<Vec<u8>> {
    let total = sealed_len(plaintext.len() as u64).ok_or(Error::Length)?;
    let mut out = Vec::with_capacity(usize::try_from(total).map_err(|_| Error::Length)?);
    let mut sealer = Sealer::new(key, id, index, plaintext.len() as u64)?;
    if plaintext.is_empty() {
        out.extend(sealer.seal_next(&[])?);
    }
    for chunk in plaintext.chunks(CHUNK) {
        out.extend(sealer.seal_next(chunk)?);
    }
    Ok(out)
}

/// Decrypts a whole object.
pub fn open_object(key: &ObjectKey, id: &ShareId, index: u32, ciphertext: &[u8]) -> Result<Vec<u8>> {
    let mut opener = Opener::new(key, id, index, ciphertext.len() as u64)?;
    let mut out = Vec::with_capacity(ciphertext.len());
    for chunk in ciphertext.chunks(SEALED_CHUNK) {
        out.extend(opener.open_next(chunk)?);
    }
    opener.finish()?;
    Ok(out)
}

/// Encrypts an object chunk by chunk, so large files never need a second full copy.
pub struct Sealer {
    cipher: Aes256Gcm,
    aad: [u8; 31],
    next: u64,
    count: u64,
    remaining: u64,
}

impl Sealer {
    /// `len` is the object's plaintext length; the sealer checks every chunk against it.
    pub fn new(key: &ObjectKey, id: &ShareId, index: u32, len: u64) -> Result<Self> {
        let count = chunk_count(len);
        if count > u64::from(u32::MAX) {
            return Err(Error::Length);
        }
        Ok(Self { cipher: cipher(key)?, aad: aad(id, index), next: 0, count, remaining: len })
    }

    /// Encrypts the next chunk. Every chunk but the last must be exactly [`CHUNK`] bytes.
    pub fn seal_next(&mut self, chunk: &[u8]) -> Result<Vec<u8>> {
        if self.next >= self.count {
            return Err(Error::Length);
        }
        let last = self.next + 1 == self.count;
        let expected = if last { self.remaining } else { CHUNK as u64 };
        if chunk.len() as u64 != expected {
            return Err(Error::Length);
        }
        let counter = u32::try_from(self.next).map_err(|_| Error::Length)?;
        let sealed = self.cipher.encrypt(&nonce(counter, last), Payload { msg: chunk, aad: &self.aad }).map_err(|_| Error::Decrypt)?;
        self.next += 1;
        self.remaining -= chunk.len() as u64;
        Ok(sealed)
    }

    /// True once the last chunk is sealed.
    pub fn is_done(&self) -> bool {
        self.next == self.count
    }
}

/// Decrypts an object chunk by chunk and refuses truncated, extended or reordered streams.
pub struct Opener {
    cipher: Aes256Gcm,
    aad: [u8; 31],
    next: u64,
    count: u64,
    sealed_remaining: u64,
}

impl Opener {
    /// `sealed_len` is the object's ciphertext length, from a validated header.
    pub fn new(key: &ObjectKey, id: &ShareId, index: u32, sealed_len: u64) -> Result<Self> {
        let len = plain_len(sealed_len).ok_or(Error::Length)?;
        let count = chunk_count(len);
        if count > u64::from(u32::MAX) {
            return Err(Error::Length);
        }
        Ok(Self { cipher: cipher(key)?, aad: aad(id, index), next: 0, count, sealed_remaining: sealed_len })
    }

    /// Decrypts the next ciphertext chunk. Every chunk but the last is [`SEALED_CHUNK`] bytes.
    pub fn open_next(&mut self, chunk: &[u8]) -> Result<Vec<u8>> {
        if self.next >= self.count {
            return Err(Error::Length);
        }
        let last = self.next + 1 == self.count;
        let expected = if last { self.sealed_remaining } else { SEALED_CHUNK as u64 };
        if chunk.len() as u64 != expected {
            return Err(Error::Length);
        }
        let counter = u32::try_from(self.next).map_err(|_| Error::Length)?;
        let plain = self.cipher.decrypt(&nonce(counter, last), Payload { msg: chunk, aad: &self.aad }).map_err(|_| Error::Decrypt)?;
        self.next += 1;
        self.sealed_remaining -= chunk.len() as u64;
        Ok(plain)
    }

    /// Fails unless the flagged last chunk was opened.
    pub fn finish(&self) -> Result<()> {
        if self.next == self.count { Ok(()) } else { Err(Error::Length) }
    }
}
