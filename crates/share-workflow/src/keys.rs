//! Identifiers and the key schedule (share-v1 §1.1–§1.3).

use crate::{Error, RandomSource, Result, b64};
use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use sha2::Sha256;
use unicode_normalization::UnicodeNormalization;
use zeroize::{Zeroize, Zeroizing};

const LINK_PROOF: &[u8] = b"lp-share/v1 link-proof";
const OPEN_PROOF: &[u8] = b"lp-share/v1 open-proof";
const OBJECT: &[u8] = b"lp-share/v1 object";

/// A share's 16-byte identifier, chosen by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShareId(pub(crate) [u8; 16]);

impl ShareId {
    /// A fresh random identifier.
    pub fn random(rng: RandomSource<'_>) -> Result<Self> {
        let mut id = [0u8; 16];
        rng(&mut id)?;
        Ok(Self(id))
    }

    /// Parses the 22-character base64url form.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() != 22 {
            return Err(Error::InvalidLink);
        }
        b64::decode_array(text).map(Self).ok_or(Error::InvalidLink)
    }

    /// The 22-character base64url form.
    pub fn encode(&self) -> String {
        b64::encode(&self.0)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// The 32-byte base key. It lives only in the link fragment and in memory, and is wiped on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct BaseKey(pub(crate) Zeroizing<[u8; 32]>);

impl std::fmt::Debug for BaseKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BaseKey(..)")
    }
}

impl BaseKey {
    pub fn random(rng: RandomSource<'_>) -> Result<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        rng(key.as_mut())?;
        Ok(Self(key))
    }

    /// Parses the 43-character base64url form.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() != 43 {
            return Err(Error::InvalidLink);
        }
        let mut raw: [u8; 32] = b64::decode_array(text).ok_or(Error::InvalidLink)?;
        let key = Self(Zeroizing::new(raw));
        raw.zeroize();
        Ok(key)
    }

    pub fn encode(&self) -> String {
        b64::encode(self.0.as_ref())
    }
}

/// A recipient or sender password: never empty, normalised to NFC, never trimmed.
#[derive(Clone)]
pub struct Password(Zeroizing<String>);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

impl Password {
    pub fn new(text: &str) -> Result<Self> {
        if text.is_empty() {
            return Err(Error::EmptyPassword);
        }
        Ok(Self(Zeroizing::new(text.nfc().collect())))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// The password text, for showing a generated password to its sender once.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// One of the Argon2id parameter sets the contract allows (share-v1 §1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KdfSet {
    /// `t=3, m=65536 KiB, p=4`: the default (RFC 9106 §4, second option).
    V1A,
    /// `t=4, m=32768 KiB, p=4`: allowed only after spec gate G4 adopts it.
    V1B,
}

impl KdfSet {
    /// `(t, m KiB, p)`.
    pub fn params(self) -> (u32, u32, u32) {
        match self {
            KdfSet::V1A => (3, 65536, 4),
            KdfSet::V1B => (4, 32768, 4),
        }
    }

    /// The set with exactly these values, if the contract allows it. Gate G4 has not adopted
    /// `v1-B`, so only `v1-A` is accepted until it does.
    pub fn from_params(t: u32, m: u32, p: u32) -> Option<Self> {
        [KdfSet::V1A].into_iter().find(|set| set.params() == (t, m, p))
    }
}

/// The password half of the key schedule, present only when a password is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordKdf {
    pub set: KdfSet,
    pub salt: [u8; 16],
}

impl PasswordKdf {
    pub fn random(set: KdfSet, rng: RandomSource<'_>) -> Result<Self> {
        let mut salt = [0u8; 16];
        rng(&mut salt)?;
        Ok(Self { set, salt })
    }

    fn stretch(&self, password: &Password) -> Result<Zeroizing<[u8; 32]>> {
        let (t, m, p) = self.set.params();
        let params = Params::new(m, t, p, Some(32)).map_err(|_| Error::Kdf)?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut out = Zeroizing::new([0u8; 32]);
        argon.hash_password_into(password.bytes(), &self.salt, out.as_mut()).map_err(|_| Error::Kdf)?;
        Ok(out)
    }
}

/// The two proofs a recipient presents. They come from a 256-bit key, so the service may store
/// and compare their SHA-256 hashes.
#[derive(Clone, PartialEq, Eq)]
pub struct Proof(pub(crate) [u8; 32]);

impl std::fmt::Debug for Proof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proof(..)")
    }
}

impl Proof {
    pub fn encode(&self) -> String {
        b64::encode(&self.0)
    }

    pub fn parse(text: &str) -> Result<Self> {
        if text.len() != 43 {
            return Err(Error::Json("a proof must be 32 bytes".into()));
        }
        b64::decode_array(text).map(Self).ok_or_else(|| Error::Json("a proof must be 32 bytes".into()))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// The link proof `L`. It does not depend on the password, so a recipient can ask for the
/// header (and learn whether a password is needed) before typing one.
pub fn link_proof(id: &ShareId, base: &BaseKey) -> Result<Proof> {
    let hk = Hkdf::<Sha256>::new(Some(&id.0), base.0.as_ref());
    let mut out = [0u8; 32];
    hk.expand(LINK_PROOF, &mut out).map_err(|_| Error::Kdf)?;
    Ok(Proof(out))
}

/// Everything derived from the base key and, if set, the password.
pub struct ShareKeys {
    prk: Hkdf<Sha256>,
}

impl ShareKeys {
    /// Runs the key schedule. With a password this runs Argon2id, which takes noticeable time
    /// and 64 MiB of memory; call it off the UI thread.
    pub fn derive(id: &ShareId, base: &BaseKey, password: Option<(&Password, &PasswordKdf)>) -> Result<Self> {
        let mut ikm = Zeroizing::new(Vec::with_capacity(64));
        ikm.extend_from_slice(base.0.as_ref());
        if let Some((password, kdf)) = password {
            ikm.extend_from_slice(kdf.stretch(password)?.as_ref());
        }
        Ok(Self { prk: Hkdf::<Sha256>::new(Some(&id.0), &ikm) })
    }

    /// The open proof `V`.
    pub fn open_proof(&self) -> Result<Proof> {
        let mut out = [0u8; 32];
        self.prk.expand(OPEN_PROOF, &mut out).map_err(|_| Error::Kdf)?;
        Ok(Proof(out))
    }

    /// The key for object `index`.
    pub fn object_key(&self, index: u32) -> Result<ObjectKey> {
        let mut out = Zeroizing::new([0u8; 32]);
        self.prk.expand_multi_info(&[OBJECT, &index.to_be_bytes()], out.as_mut()).map_err(|_| Error::Kdf)?;
        Ok(ObjectKey(out))
    }
}

/// The AES-256-GCM key for one object, wiped on drop.
pub struct ObjectKey(pub(crate) Zeroizing<[u8; 32]>);
