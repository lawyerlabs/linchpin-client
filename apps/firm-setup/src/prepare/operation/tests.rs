use super::*;
use crate::prepare::{ImageEngine, PullError, feed::FeedError};
use crate::release::tests::{synthetic_v2, synthetic_v2_release, verify_synthetic};
use std::cell::RefCell;
use std::collections::VecDeque;

struct Feed(RefCell<VecDeque<Result<Vec<u8>, FeedError>>>);
impl ReleaseFeed for Feed {
    fn fetch_current(&self) -> Result<Vec<u8>, FeedError> {
        self.0.borrow_mut().pop_front().unwrap()
    }
}
#[derive(Default)]
struct Engine {
    calls: usize,
    fail_at: Option<usize>,
    mismatch_at: Option<usize>,
}
impl ImageEngine for Engine {
    fn pull(&mut self, reference: &str) -> Result<String, PullError> {
        self.calls += 1;
        if self.fail_at == Some(self.calls) {
            Err(PullError)
        } else if self.mismatch_at == Some(self.calls) {
            Ok("different-image".into())
        } else {
            Ok(reference.into())
        }
    }
}
fn feed(values: Vec<Result<Vec<u8>, FeedError>>) -> Feed {
    Feed(RefCell::new(values.into()))
}

#[test]
fn decline_never_fetches_again_or_writes() {
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let mut engine = Engine::default();
    assert!(matches!(execute_with(candidate, Choice::Decline, &feed, dir.path(), &mut engine, verify_synthetic), Ok(Completion::Declined)));
    assert_eq!(engine.calls, 0);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn changed_or_unavailable_feed_never_pulls_or_writes() {
    let raw = synthetic_v2("published");
    let mut changed = raw.clone();
    changed.push(b' ');
    for next in [Ok(changed), Ok(synthetic_v2("withdrawn")), Err(FeedError::Unavailable)] {
        let feed = feed(vec![Ok(raw.clone()), next]);
        let dir = tempfile::tempdir().unwrap();
        let candidate = preview_with(&feed, verify_synthetic).unwrap();
        let mut engine = Engine::default();
        assert!(execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut engine, verify_synthetic).is_err());
        assert_eq!(engine.calls, 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[test]
fn partial_failure_is_journalled_and_stops_pulling() {
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let mut engine = Engine { fail_at: Some(2), ..Engine::default() };
    let result = execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut engine, verify_synthetic).unwrap();
    assert!(matches!(result, Completion::Attempted(Err(PrepareFailure { reason: Failure::PullFailed, .. }))));
    assert_eq!(engine.calls, 2);
    assert!(
        matches!(outcome::status(dir.path()).unwrap(), outcome::Status::Failed { verified_roles, class: outcome::FailureClass::PullFailed, .. } if verified_roles == ["linchpin-web"])
    );
}

#[test]
fn successful_pull_is_journalled() {
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let mut engine = Engine::default();
    assert!(matches!(execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut engine, verify_synthetic), Ok(Completion::Attempted(Ok(_)))));
    assert!(matches!(outcome::status(dir.path()).unwrap(), outcome::Status::Prepared { .. }));
}

#[test]
fn corrupt_accepted_state_fails_before_engine_and_journal() {
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("accepted-release.json"), b"invalid").unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let mut engine = Engine::default();
    assert!(matches!(
        execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut engine, verify_synthetic),
        Err(Error::State(RecordError::Corrupt))
    ));
    assert_eq!(engine.calls, 0);
    assert_eq!(outcome::status(dir.path()).unwrap(), outcome::Status::Empty);
}

#[test]
fn journal_failure_prevents_pulls_and_is_uncertain() {
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preparation-outcome.lock"), b"").unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    let mut engine = Engine::default();
    assert!(matches!(
        execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut engine, verify_synthetic),
        Err(Error::JournalUncertain { checked: None, .. })
    ));
    assert_eq!(engine.calls, 0);
}

#[test]
fn failed_journal_publication_reports_uncertain_even_after_successful_pulls() {
    struct DamagingEngine<'a>(&'a Path);
    impl ImageEngine for DamagingEngine<'_> {
        fn pull(&mut self, reference: &str) -> Result<String, PullError> {
            std::fs::write(self.0.join("preparation-outcome.json"), b"invalid").unwrap();
            Ok(reference.into())
        }
    }
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    assert!(matches!(
        execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut DamagingEngine(dir.path()), verify_synthetic),
        Err(Error::JournalUncertain { checked: Some(Ok(_)), .. })
    ));
    assert_eq!(outcome::status(dir.path()).unwrap(), outcome::Status::Interrupted);
}

fn prepare_revision(directory: &Path, revision: u64, release_id: &str, engine: &mut Engine) -> Result<Completion, Error> {
    let raw = synthetic_v2_release(revision, release_id, "published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    execute_with(candidate, Choice::Confirm, &feed, directory, engine, verify_synthetic)
}

#[test]
fn confirmed_revision_is_the_floor_even_when_a_newer_pull_fails() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(matches!(prepare_revision(root, 5, "first", &mut Engine::default()), Ok(Completion::Attempted(Ok(_)))));
    assert!(matches!(prepare_revision(root, 5, "first", &mut Engine::default()), Ok(Completion::Attempted(Ok(_)))));
    assert!(matches!(
        prepare_revision(root, 6, "newer", &mut Engine { mismatch_at: Some(2), ..Engine::default() }),
        Ok(Completion::Attempted(Err(PrepareFailure { reason: Failure::ImageMismatch, .. })))
    ));
    let saved = outcome::status(root).unwrap();
    assert!(matches!(saved, outcome::Status::Failed { class: outcome::FailureClass::ImageMismatch, .. }));
    let mut engine = Engine::default();
    assert!(matches!(prepare_revision(root, 5, "first", &mut engine), Err(Error::State(RecordError::Downgrade))));
    assert!(matches!(prepare_revision(root, 6, "conflict", &mut engine), Err(Error::State(RecordError::Conflict))));
    assert_eq!(engine.calls, 0);
    assert_eq!(outcome::status(root).unwrap(), saved);
}

#[test]
fn a_busy_accepted_state_refuses_to_begin_an_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let _guard = PreparationGuard::acquire(root).unwrap();
    let mut engine = Engine::default();
    assert!(matches!(prepare_revision(root, 5, "first", &mut engine), Err(Error::State(RecordError::Busy))));
    assert_eq!(engine.calls, 0);
    assert_eq!(outcome::status(root).unwrap(), outcome::Status::Empty);
}

#[test]
fn guard_is_held_during_engine_access() {
    struct GuardCheckingEngine<'a>(&'a Path);
    impl ImageEngine for GuardCheckingEngine<'_> {
        fn pull(&mut self, reference: &str) -> Result<String, PullError> {
            assert!(matches!(PreparationGuard::acquire(self.0), Err(RecordError::Busy)));
            Ok(reference.into())
        }
    }
    let raw = synthetic_v2("published");
    let feed = feed(vec![Ok(raw.clone()), Ok(raw)]);
    let dir = tempfile::tempdir().unwrap();
    let candidate = preview_with(&feed, verify_synthetic).unwrap();
    assert!(matches!(
        execute_with(candidate, Choice::Confirm, &feed, dir.path(), &mut GuardCheckingEngine(dir.path()), verify_synthetic),
        Ok(Completion::Attempted(Ok(_)))
    ));
}
