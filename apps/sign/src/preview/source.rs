//! Immutable document bytes plus their SHA-256 identity.
//!
//! [`PdfSource`] is cheap to clone and safe to share with a worker thread.
//! It is the single source of truth for byte identity: the preview never writes back.
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Immutable document bytes plus their SHA-256. Cheap to clone; bytes are shared by reference.
#[derive(Clone, Debug)]
pub struct PdfSource {
    digest: [u8; 32],
    bytes: Arc<Vec<u8>>,
}

impl PdfSource {
    /// Wraps `bytes` in an Arc and computes their SHA-256.
    pub fn new(bytes: Vec<u8>) -> Self {
        let digest = Sha256::digest(&bytes).into();
        Self { digest, bytes: Arc::new(bytes) }
    }

    /// Reuses an already-computed digest and an Arc from the caller.
    /// Use this when the caller (such as `preparation::Pdf`) already holds an Arc.
    pub fn from_arc(digest: [u8; 32], bytes: Arc<Vec<u8>>) -> Self {
        Self { digest, bytes }
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn bytes(&self) -> &Arc<Vec<u8>> {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// First four digest bytes as hex: a compact label for status lines.
    pub fn short_digest(&self) -> String {
        self.digest[..4].iter().map(|b| format!("{b:02x}")).collect()
    }
}
