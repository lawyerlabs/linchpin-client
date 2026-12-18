//! The public header (share-v1 §1.6). Receivers validate it before they allocate anything from
//! it, so a hostile server cannot weaken the KDF, exhaust memory or drop files.

use crate::keys::{KdfSet, PasswordKdf};
use crate::manifest::Manifest;
use crate::stream::{CHUNK, sealed_len};
use crate::{Error, Result, b64};
use serde::{Deserialize, Serialize};

/// Most objects a share can hold: the manifest plus [`crate::manifest::MAX_FILES`] files.
const MAX_OBJECTS: usize = crate::manifest::MAX_FILES + 1;

/// The header as it travels on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub v: u32,
    pub chunk: u64,
    pub kdf: Option<KdfJson>,
    pub objects: Vec<ObjectEntry>,
}

/// The Argon2id parameters as they travel on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KdfJson {
    pub alg: String,
    pub t: u32,
    pub m: u32,
    pub p: u32,
    pub salt: String,
}

/// One object's index and ciphertext length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectEntry {
    pub i: u32,
    pub size: u64,
}

impl Header {
    /// Builds the header for a sealed share.
    pub fn new(kdf: Option<&PasswordKdf>, sealed_sizes: &[u64]) -> Self {
        Self {
            v: 1,
            chunk: CHUNK as u64,
            kdf: kdf.map(|k| {
                let (t, m, p) = k.set.params();
                KdfJson { alg: "argon2id".into(), t, m, p, salt: b64::encode(&k.salt) }
            }),
            objects: sealed_sizes.iter().enumerate().map(|(i, &size)| ObjectEntry { i: i as u32, size }).collect(),
        }
    }

    /// Checks everything that can be checked before decryption, and returns the password KDF
    /// if the share has one.
    pub fn validate(&self) -> Result<Option<PasswordKdf>> {
        if self.v != 1 {
            return Err(Error::InvalidHeader("unknown version"));
        }
        if self.chunk != CHUNK as u64 {
            return Err(Error::InvalidHeader("chunk size"));
        }
        if self.objects.is_empty() || self.objects.len() > MAX_OBJECTS {
            return Err(Error::InvalidHeader("object count"));
        }
        for (k, entry) in self.objects.iter().enumerate() {
            if entry.i as usize != k {
                return Err(Error::InvalidHeader("object indexes"));
            }
            if crate::stream::plain_len(entry.size).is_none() {
                return Err(Error::InvalidHeader("object size"));
            }
        }
        let total = self.objects.iter().try_fold(0u64, |total, object| total.checked_add(object.size)).ok_or(Error::InvalidHeader("total size"))?;
        let ceiling = sealed_len(crate::manifest::MAX_NOTE as u64 + crate::manifest::MAX_TOTAL)
            .and_then(|v| v.checked_add(16 * MAX_OBJECTS as u64 + 65536))
            .ok_or(Error::Length)?;
        if total > ceiling {
            return Err(Error::InvalidHeader("total size"));
        }
        match &self.kdf {
            None => Ok(None),
            Some(k) => {
                if k.alg != "argon2id" {
                    return Err(Error::InvalidHeader("unknown KDF"));
                }
                let set = KdfSet::from_params(k.t, k.m, k.p).ok_or(Error::InvalidHeader("KDF parameters"))?;
                if k.salt.len() != 22 {
                    return Err(Error::InvalidHeader("salt"));
                }
                let salt = b64::decode_array(&k.salt).ok_or(Error::InvalidHeader("salt"))?;
                Ok(Some(PasswordKdf { set, salt }))
            }
        }
    }

    /// After object 0 is decrypted: checks that the header has exactly one object per file and
    /// that each file object's ciphertext length matches the manifest's plaintext size.
    pub fn check_against(&self, manifest: &Manifest) -> Result<()> {
        if self.objects.len() != manifest.files.len() + 1 {
            return Err(Error::InvalidHeader("object count does not match the manifest"));
        }
        for (entry, file) in self.objects[1..].iter().zip(&manifest.files) {
            if sealed_len(file.size) != Some(entry.size) {
                return Err(Error::InvalidHeader("object size does not match the manifest"));
            }
        }
        Ok(())
    }
}
