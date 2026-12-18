use super::*;
use std::cell::RefCell;
use std::path::PathBuf;

const ID: &str = "e7210934-7fa2-4b87-a10f-0185f8b7c321";

struct Store {
    pending: RefCell<Option<[u8; 32]>>,
    active: RefCell<Option<[u8; 32]>>,
    fail_stage: bool,
    fail_commit: bool,
}
impl Store {
    fn new() -> Self {
        Self { pending: RefCell::new(None), active: RefCell::new(None), fail_stage: false, fail_commit: false }
    }
}
impl CredentialStore for Store {
    fn load_or_stage(&self, _: &str) -> Result<[u8; 32], StoreError> {
        if self.fail_stage {
            return Err(StoreError);
        }
        let mut p = self.pending.borrow_mut();
        Ok(*p.get_or_insert([23; 32]))
    }
    fn promote(&self, _: &str, credential: &[u8; 32]) -> Result<PathBuf, StoreError> {
        if self.fail_commit || self.active.borrow().is_some() {
            return Err(StoreError);
        }
        *self.active.borrow_mut() = Some(*credential);
        Ok(PathBuf::from("protected/credential"))
    }
}
struct Transport {
    result: Result<Response, TransportError>,
    bodies: RefCell<Vec<Vec<u8>>>,
}
impl super::Transport for Transport {
    fn post_enrol(&self, body: &[u8], _: usize) -> Result<Response, TransportError> {
        self.bodies.borrow_mut().push(body.to_vec());
        self.result.clone()
    }
}
fn transport(status: u16, body: &[u8]) -> Transport {
    Transport { result: Ok(Response { status, body: body.to_vec() }), bodies: RefCell::new(Vec::new()) }
}
#[test]
fn success_sends_contract_and_promotes() {
    let store = Store::new();
    let net = transport(204, b"");
    let result = enrol(ID, &store, &net).unwrap();
    assert_eq!(result.deployment, ID);
    assert_eq!(result.credential_path, PathBuf::from("protected/credential"));
    let parsed: serde_json::Value = serde_json::from_slice(&net.bodies.borrow()[0]).unwrap();
    assert_eq!(parsed["deployment"], ID);
    assert_eq!(parsed["credential"], "FxcXFxcXFxcXFxcXFxcXFxcXFxcXFxcXFxcXFxcXFxc");
    assert!(store.active.borrow().is_some());
}
#[test]
fn failure_never_promotes_and_retry_reuses_pending() {
    let store = Store::new();
    let lost = Transport { result: Err(TransportError), bodies: RefCell::new(Vec::new()) };
    assert_eq!(enrol(ID, &store, &lost), Err(EnrolError::Unavailable));
    assert!(store.active.borrow().is_none());
    let retry = transport(204, b"");
    assert!(enrol(ID, &store, &retry).is_ok());
    assert_eq!(lost.bodies.borrow()[0], retry.bodies.borrow()[0]);
}
#[test]
fn denied_and_malformed_responses_do_not_promote() {
    for (status, body, expected) in [
        (409, &b"no"[..], EnrolError::Denied),
        (204, &b"unexpected"[..], EnrolError::InvalidResponse),
        (200, &b"{}"[..], EnrolError::InvalidResponse),
        (503, &b"unavailable"[..], EnrolError::Unavailable),
    ] {
        let store = Store::new();
        assert_eq!(enrol(ID, &store, &transport(status, body)), Err(expected));
        assert!(store.active.borrow().is_none());
    }
}
#[test]
fn local_failure_preserves_previous_and_pending_for_retry() {
    let mut store = Store::new();
    *store.active.borrow_mut() = Some([9; 32]);
    store.fail_commit = true;
    assert_eq!(enrol(ID, &store, &transport(204, b"")), Err(EnrolError::LocalAfterRemote));
    assert_eq!(*store.active.borrow(), Some([9; 32]));
    assert_eq!(*store.pending.borrow(), Some([23; 32]));
    store.fail_stage = true;
    let net = transport(204, b"");
    assert_eq!(enrol(ID, &store, &net), Err(EnrolError::Local));
    assert!(net.bodies.borrow().is_empty());
}
#[test]
fn retry_after_remote_success_and_local_failure_reuses_secret() {
    let mut store = Store::new();
    store.fail_commit = true;
    let first = transport(204, b"");
    assert_eq!(enrol(ID, &store, &first), Err(EnrolError::LocalAfterRemote));
    store.fail_commit = false;
    let retry = transport(204, b"");
    assert!(enrol(ID, &store, &retry).is_ok());
    assert_eq!(first.bodies.borrow()[0], retry.bodies.borrow()[0]);
}

#[test]
fn rejects_invalid_identifier_without_local_or_network_access() {
    for id in ["00000000-0000-0000-0000-000000000000", "invalid", "E7210934-7fa2-4b87-a10f-0185f8b7c321"] {
        let store = Store::new();
        let net = transport(204, b"");
        assert_eq!(enrol(id, &store, &net), Err(EnrolError::InvalidDeployment));
        assert!(store.pending.borrow().is_none());
        assert!(net.bodies.borrow().is_empty());
    }
}
