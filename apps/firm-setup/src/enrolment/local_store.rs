//! Credential-store state machine and the application's local store.
//!
//! `LocalCredentialStore` is fail-closed everywhere except Windows builds with the `protected-store`
//! feature, where it delegates to the protected `WindowsBackend` (see
//! `linchpin/contracts/firm-apps/windows-credential-store.md`). A backend must establish the guarantees on
//! `ProtectedTransaction`; ordinary inherited Windows ACLs are not sufficient evidence.

use std::path::PathBuf;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

use super::{CredentialStore, StoreError, valid_deployment};

/// Fail-closed store unless the protected Windows backend is compiled in.
pub struct LocalCredentialStore;

impl LocalCredentialStore {
    /// This installation's deployment, staged on first use in the protected store.
    #[cfg(all(windows, feature = "protected-store"))]
    pub fn installation_deployment(&self) -> Result<String, StoreError> {
        Store::new(super::windows_store::WindowsBackend::for_current_user()?).installation_deployment()
    }

    /// Read the exact credential promoted by enrolment. Never stages or replaces one.
    #[cfg(all(windows, feature = "protected-store"))]
    pub fn load_enrolled(&self, deployment: &str) -> Result<[u8; 32], StoreError> {
        Store::new(super::windows_store::WindowsBackend::for_current_user()?).load_enrolled(deployment)
    }

    /// This installation's deployment, staged on first use in the protected store.
    #[cfg(not(all(windows, feature = "protected-store")))]
    pub fn installation_deployment(&self) -> Result<String, StoreError> {
        Err(StoreError)
    }

    /// Enrolled credentials are unavailable without the protected backend.
    #[cfg(not(all(windows, feature = "protected-store")))]
    pub fn load_enrolled(&self, _deployment: &str) -> Result<[u8; 32], StoreError> {
        Err(StoreError)
    }
}

#[cfg(all(windows, feature = "protected-store"))]
impl CredentialStore for LocalCredentialStore {
    fn load_or_stage(&self, deployment: &str) -> Result<[u8; 32], StoreError> {
        Store::new(super::windows_store::WindowsBackend::for_current_user()?).load_or_stage(deployment)
    }

    fn promote(&self, deployment: &str, credential: &[u8; 32]) -> Result<PathBuf, StoreError> {
        Store::new(super::windows_store::WindowsBackend::for_current_user()?).promote(deployment, credential)
    }
}

#[cfg(not(all(windows, feature = "protected-store")))]
impl CredentialStore for LocalCredentialStore {
    fn load_or_stage(&self, _deployment: &str) -> Result<[u8; 32], StoreError> {
        Err(StoreError)
    }

    fn promote(&self, _deployment: &str, _credential: &[u8; 32]) -> Result<PathBuf, StoreError> {
        Err(StoreError)
    }
}

/// A transaction spanning all record reads, generation and publications.
///
/// A real implementation must acquire an interprocess exclusive lock before
/// starting, validate that the protected directory and every ancestor cannot
/// be substituted, and prove owner-only access (including existing files).
/// The lock must remain held until the closure returns. Reads must reject
/// links, non-regular files and oversized records. Publishing must atomically
/// create without replacement, synchronise the file and directory before
/// returning success, and leave the existing record unchanged on failure.
/// An uncertain publication must return an error; the next transaction must
/// observe either the complete record or no record. Before returning an
/// existing record, reads must ensure it and its directory are synchronised,
/// including after an earlier uncertain publication. `usable_path` must name
/// the same verified protected file without reopening a substitution window.
/// `random` must use an OS CSPRNG. None of these properties is supplied by
/// this trait itself.
pub trait ProtectedTransaction {
    fn read_pending(&mut self) -> Result<Option<Vec<u8>>, StoreError>;
    fn read_usable(&mut self) -> Result<Option<Vec<u8>>, StoreError>;
    fn random(&mut self) -> Result<[u8; 32], StoreError>;
    fn publish_pending(&mut self, bytes: &[u8]) -> Result<(), StoreError>;
    fn publish_usable(&mut self, bytes: &[u8]) -> Result<(), StoreError>;
    fn usable_path(&self) -> Result<PathBuf, StoreError>;
}

/// Runs a closure under a protected, interprocess-exclusive transaction.
/// Implementations are security critical and must meet the transaction contract.
pub trait ProtectedBackend {
    type Transaction: ProtectedTransaction;
    fn transaction<T>(&self, action: impl FnOnce(&mut Self::Transaction) -> Result<T, StoreError>) -> Result<T, StoreError>;
}

/// Shared state machine for a future verified protected backend.
pub struct Store<B> {
    backend: B,
}

impl<B> Store<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}

fn pending_record(deployment: &str, credential: &[u8; 32]) -> Zeroizing<Vec<u8>> {
    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential));
    let mut record = Zeroizing::new(Vec::with_capacity(deployment.len() + 1 + encoded.len()));
    record.extend_from_slice(deployment.as_bytes());
    record.push(b'\n');
    record.extend_from_slice(encoded.as_bytes());
    record
}

fn parse_pending(bytes: &[u8], deployment: &str) -> Result<[u8; 32], StoreError> {
    let separator = bytes.iter().position(|byte| *byte == b'\n').ok_or(StoreError)?;
    let (stored_deployment, encoded_with_separator) = bytes.split_at(separator);
    let encoded = &encoded_with_separator[1..];
    if stored_deployment != deployment.as_bytes() {
        return Err(StoreError);
    }
    // 32 bytes take 43 unpadded base64url characters. Decode directly into
    // secret storage; the decoder rejects non-canonical trailing bits.
    if encoded.len() != 43 {
        return Err(StoreError);
    }
    let mut credential = Zeroizing::new([0; 32]);
    let decoded = URL_SAFE_NO_PAD.decode_slice(encoded, credential.as_mut()).map_err(|_| StoreError)?;
    if decoded != credential.len() {
        return Err(StoreError);
    }
    Ok(*credential)
}

/// Canonical lowercase UUID v4 text from 16 random bytes.
fn uuid_v4(random: &[u8; 32]) -> String {
    let mut b = [0u8; 16];
    for (dst, src) in b.iter_mut().zip(random) {
        *dst = *src;
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let mut text = String::with_capacity(36);
    for (i, byte) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

impl<B: ProtectedBackend> Store<B> {
    /// Returns this installation's deployment, staging a new deployment and credential on first use.
    pub fn installation_deployment(&self) -> Result<String, StoreError> {
        self.backend.transaction(|tx| {
            let pending = tx.read_pending()?.map(Zeroizing::new);
            let usable = tx.read_usable()?.map(Zeroizing::new);
            match pending {
                Some(bytes) => {
                    let separator = bytes.iter().position(|byte| *byte == b'\n').ok_or(StoreError)?;
                    let deployment = std::str::from_utf8(bytes.split_at(separator).0).map_err(|_| StoreError)?;
                    if !valid_deployment(deployment) {
                        return Err(StoreError);
                    }
                    let credential = Zeroizing::new(parse_pending(&bytes, deployment)?);
                    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
                    if usable.as_ref().is_some_and(|value| value.as_slice() != encoded.as_bytes()) {
                        return Err(StoreError);
                    }
                    Ok(deployment.to_owned())
                }
                None => {
                    if usable.is_some() {
                        return Err(StoreError);
                    }
                    let seed = Zeroizing::new(tx.random()?);
                    let deployment = uuid_v4(&seed);
                    let credential = Zeroizing::new(tx.random()?);
                    tx.publish_pending(&pending_record(&deployment, &credential))?;
                    Ok(deployment)
                }
            }
        })
    }
}

impl<B: ProtectedBackend> Store<B> {
    /// Return only a fully promoted credential whose pending and usable records agree.
    pub fn load_enrolled(&self, deployment: &str) -> Result<[u8; 32], StoreError> {
        if !valid_deployment(deployment) {
            return Err(StoreError);
        }
        self.backend.transaction(|tx| {
            let pending = Zeroizing::new(tx.read_pending()?.ok_or(StoreError)?);
            let credential = Zeroizing::new(parse_pending(&pending, deployment)?);
            let usable = Zeroizing::new(tx.read_usable()?.ok_or(StoreError)?);
            let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
            if usable.as_slice() != encoded.as_bytes() {
                return Err(StoreError);
            }
            Ok(*credential)
        })
    }
}

impl<B: ProtectedBackend> CredentialStore for Store<B> {
    fn load_or_stage(&self, deployment: &str) -> Result<[u8; 32], StoreError> {
        if !valid_deployment(deployment) {
            return Err(StoreError);
        }
        self.backend.transaction(|tx| {
            let pending = tx.read_pending()?.map(Zeroizing::new);
            let usable = tx.read_usable()?.map(Zeroizing::new);
            match pending {
                Some(bytes) => {
                    let credential = Zeroizing::new(parse_pending(&bytes, deployment)?);
                    let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential.as_ref()));
                    if usable.as_ref().is_some_and(|value| value.as_slice() != encoded.as_bytes()) {
                        return Err(StoreError);
                    }
                    Ok(*credential)
                }
                None => {
                    if usable.is_some() {
                        return Err(StoreError);
                    }
                    let credential = Zeroizing::new(tx.random()?);
                    tx.publish_pending(&pending_record(deployment, &credential))?;
                    Ok(*credential)
                }
            }
        })
    }

    fn promote(&self, deployment: &str, credential: &[u8; 32]) -> Result<PathBuf, StoreError> {
        if !valid_deployment(deployment) {
            return Err(StoreError);
        }
        self.backend.transaction(|tx| {
            let pending = Zeroizing::new(tx.read_pending()?.ok_or(StoreError)?);
            let staged = Zeroizing::new(parse_pending(&pending, deployment)?);
            if *staged != *credential {
                return Err(StoreError);
            }
            let encoded = Zeroizing::new(URL_SAFE_NO_PAD.encode(credential));
            match tx.read_usable()?.map(Zeroizing::new) {
                Some(existing) if existing.as_slice() != encoded.as_bytes() => return Err(StoreError),
                Some(_) => {}
                None => tx.publish_usable(encoded.as_bytes())?,
            }
            tx.usable_path()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const DEPLOYMENT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const OTHER: &str = "11234567-89ab-cdef-0123-456789abcdef";

    #[derive(Default)]
    struct Memory {
        pending: Option<Vec<u8>>,
        usable: Option<Vec<u8>>,
        generation: u8,
        fail_publish: bool,
    }

    impl ProtectedTransaction for Memory {
        fn read_pending(&mut self) -> Result<Option<Vec<u8>>, StoreError> {
            Ok(self.pending.clone())
        }
        fn read_usable(&mut self) -> Result<Option<Vec<u8>>, StoreError> {
            Ok(self.usable.clone())
        }
        fn random(&mut self) -> Result<[u8; 32], StoreError> {
            self.generation += 1;
            Ok([self.generation; 32])
        }
        fn publish_pending(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
            if self.pending.is_some() {
                return Err(StoreError);
            }
            self.pending = Some(bytes.to_vec());
            Ok(())
        }
        fn publish_usable(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
            if self.fail_publish || self.usable.is_some() {
                return Err(StoreError);
            }
            self.usable = Some(bytes.to_vec());
            Ok(())
        }
        fn usable_path(&self) -> Result<PathBuf, StoreError> {
            Ok(PathBuf::from("synthetic-usable"))
        }
    }

    impl ProtectedBackend for Mutex<Memory> {
        type Transaction = Memory;
        fn transaction<T>(&self, action: impl FnOnce(&mut Memory) -> Result<T, StoreError>) -> Result<T, StoreError> {
            let mut guard = self.lock().map_err(|_| StoreError)?;
            action(&mut guard)
        }
    }

    #[test]
    fn staging_and_promotion_are_idempotent_and_bound_to_one_deployment() {
        let store = Store::new(Mutex::new(Memory::default()));
        let first = store.load_or_stage(DEPLOYMENT).ok().expect("stage");
        assert!(store.load_enrolled(DEPLOYMENT).is_err());
        assert_eq!(store.load_or_stage(DEPLOYMENT).ok(), Some(first));
        assert!(store.load_or_stage(OTHER).is_err());
        assert!(store.promote(DEPLOYMENT, &[9; 32]).is_err());
        let path = store.promote(DEPLOYMENT, &first).ok().expect("promote");
        assert_eq!(store.promote(DEPLOYMENT, &first).ok(), Some(path));
        assert_eq!(store.load_or_stage(DEPLOYMENT).ok(), Some(first));
        assert_eq!(store.load_enrolled(DEPLOYMENT).ok(), Some(first));
        assert!(store.load_enrolled(OTHER).is_err());
        let state = store.backend.lock().expect("lock");
        assert_eq!(state.usable.as_deref(), Some(URL_SAFE_NO_PAD.encode(first).as_bytes()));
        assert!(state.pending.is_some());
    }

    #[test]
    fn failed_promotion_keeps_pending_for_retry() {
        let store = Store::new(Mutex::new(Memory::default()));
        let credential = store.load_or_stage(DEPLOYMENT).ok().expect("stage");
        store.backend.lock().expect("lock").fail_publish = true;
        assert!(store.promote(DEPLOYMENT, &credential).is_err());
        assert_eq!(store.load_or_stage(DEPLOYMENT).ok(), Some(credential));
        store.backend.lock().expect("lock").fail_publish = false;
        assert!(store.promote(DEPLOYMENT, &credential).is_ok());
    }

    #[test]
    fn corrupt_or_ambiguous_records_fail_closed() {
        for state in [
            Memory { pending: Some(b"bad".to_vec()), ..Memory::default() },
            Memory { usable: Some(b"orphan".to_vec()), ..Memory::default() },
            Memory { pending: Some(pending_record(DEPLOYMENT, &[1; 32]).to_vec()), usable: Some(b"different".to_vec()), ..Memory::default() },
        ] {
            let store = Store::new(Mutex::new(state));
            assert!(store.load_or_stage(DEPLOYMENT).is_err());
            assert!(store.promote(DEPLOYMENT, &[1; 32]).is_err());
        }
    }

    #[cfg(not(all(windows, feature = "protected-store")))]
    #[test]
    fn local_store_is_fail_closed_without_the_protected_backend() {
        assert!(LocalCredentialStore.load_or_stage(DEPLOYMENT).is_err());
        assert!(LocalCredentialStore.promote(DEPLOYMENT, &[1; 32]).is_err());
        assert!(LocalCredentialStore.installation_deployment().is_err());
    }

    #[test]
    fn installation_deployment_is_a_stable_v4_uuid_that_enrolment_accepts() {
        let store = Store::new(Mutex::new(Memory::default()));
        let deployment = store.installation_deployment().ok().expect("first call");
        assert!(valid_deployment(&deployment));
        assert_eq!(deployment.as_bytes().get(14), Some(&b'4'));
        assert_eq!(store.installation_deployment().ok().as_deref(), Some(deployment.as_str()));
        let credential = store.load_or_stage(&deployment).ok().expect("stage");
        store.promote(&deployment, &credential).ok().expect("promote");
        assert_eq!(store.installation_deployment().ok().as_deref(), Some(deployment.as_str()));
    }

    #[test]
    fn installation_deployment_fails_closed_on_ambiguous_or_corrupt_records() {
        let mut bad_credential = DEPLOYMENT.as_bytes().to_vec();
        bad_credential.extend_from_slice(b"\nnot-a-credential");
        for state in [
            Memory { usable: Some(b"orphan".to_vec()), ..Memory::default() },
            Memory { pending: Some(b"bad".to_vec()), ..Memory::default() },
            Memory { pending: Some(bad_credential), ..Memory::default() },
            Memory { pending: Some(pending_record(DEPLOYMENT, &[1; 32]).to_vec()), usable: Some(b"different".to_vec()), ..Memory::default() },
        ] {
            assert!(Store::new(Mutex::new(state)).installation_deployment().is_err());
        }
    }
}
