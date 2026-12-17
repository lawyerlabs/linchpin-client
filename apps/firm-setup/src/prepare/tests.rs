use super::*;
use crate::release::tests::{synthetic_envelope, synthetic_v2, verify_synthetic};

#[derive(Default)]
struct Engine {
    calls: Vec<String>,
    fail_at: Option<usize>,
    mismatch_at: Option<usize>,
}

impl ImageEngine for Engine {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        self.calls.push(reference.to_owned());
        if self.fail_at == Some(self.calls.len()) {
            Err(PullError)
        } else if self.mismatch_at == Some(self.calls.len()) {
            Ok("wrong-digest".into())
        } else {
            Ok(reference.into())
        }
    }
}

#[test]
fn only_published_v2_can_be_confirmed_and_changed_bytes_never_pull() {
    let mut engine = Engine::default();
    assert!(matches!(inspect_with(&synthetic_envelope(1, "v1", "published"), verify_synthetic), Err(Failure::NotPublishedV2)));
    assert!(matches!(inspect_with(&synthetic_v2("withdrawn"), verify_synthetic), Err(Failure::NotPublishedV2)));
    let raw = synthetic_v2("published");
    let candidate = inspect_with(&raw, verify_synthetic).unwrap();
    let mut changed = raw.clone();
    changed.push(b' '); // still valid JSON and signature, but not the confirmed envelope
    assert_eq!(prepare_with(candidate, &changed, &mut engine, verify_synthetic).unwrap_err().reason, Failure::EnvelopeChanged);
    assert!(engine.calls.is_empty());
}

#[test]
fn confirmation_reverifies_before_engine_access() {
    fn reject(_: &[u8]) -> Result<VerifiedRelease, VerifyError> {
        Err(VerifyError::Signature)
    }
    let raw = synthetic_v2("published");
    let candidate = inspect_with(&raw, verify_synthetic).unwrap();
    let mut engine = Engine::default();
    assert_eq!(prepare_with(candidate, &raw, &mut engine, reject).unwrap_err().reason, Failure::InvalidRelease(VerifyError::Signature));
    assert!(engine.calls.is_empty());
}

#[test]
fn pulls_only_verified_references_and_stops_with_partial_progress() {
    let raw = synthetic_v2("published");
    let candidate = inspect_with(&raw, verify_synthetic).unwrap();
    let expected: Vec<_> = candidate.release().manifest().images.iter().map(|image| image.reference.clone()).collect();
    let mut engine = Engine::default();
    let result = prepare_with(candidate, &raw, &mut engine, verify_synthetic).unwrap();
    assert_eq!(engine.calls, expected);
    assert_eq!(result.verified_roles.len(), expected.len());
    for (fail_at, mismatch, reason) in [(2, false, Failure::PullFailed), (3, true, Failure::ImageMismatch)] {
        let candidate = inspect_with(&raw, verify_synthetic).unwrap();
        let mut engine = Engine { fail_at: (!mismatch).then_some(fail_at), mismatch_at: mismatch.then_some(fail_at), ..Engine::default() };
        let failure = prepare_with(candidate, &raw, &mut engine, verify_synthetic).unwrap_err();
        assert_eq!(failure.reason, reason);
        assert_eq!(failure.verified_roles.len(), fail_at - 1);
        assert_eq!(failure.failed_role.as_deref(), Some(if mismatch { "share" } else { "auth" }));
        assert_eq!(engine.calls, expected[..fail_at]);
    }
}
