//! Read-only preview followed by a separately confirmed, journalled preparation.

use std::path::Path;

use super::{
    Candidate, Failure, ImageEngine, PrepareFailure, Prepared, Verify,
    feed::{FeedError, ReleaseFeed},
    inspect_with, outcome, pull_verified,
};
use crate::{
    release::verify_envelope,
    release_state::{PreparationGuard, RecordError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Decline,
    Confirm,
}

#[derive(Debug)]
pub enum Error {
    Feed(FeedError),
    Release(Failure),
    State(RecordError),
    /// Journal creation or publication failed; durable outcome requires investigation.
    JournalUncertain {
        error: outcome::Error,
        checked: Option<Result<Prepared, PrepareFailure>>,
    },
}

#[derive(Debug)]
pub enum Completion {
    Declined,
    Attempted(Result<Prepared, PrepareFailure>),
}

/// Fetch and verify a candidate without creating files or invoking the engine.
pub fn preview(feed: &impl ReleaseFeed) -> Result<Candidate, Error> {
    preview_with(feed, verify_envelope)
}

pub(crate) fn preview_with(feed: &impl ReleaseFeed, verify: Verify) -> Result<Candidate, Error> {
    let bytes = feed.fetch_current().map_err(Error::Feed)?;
    inspect_with(&bytes, verify).map_err(Error::Release)
}

/// Consume the preview. Declining does not fetch or touch local state.
/// The directory must satisfy both storage contracts. Confirmation accepts verified
/// metadata before pulling; that revision floor survives an image failure and
/// never means the release is prepared, applied, or running.
pub fn execute(
    candidate: Candidate,
    choice: Choice,
    feed: &impl ReleaseFeed,
    directory: &Path,
    engine: &mut impl ImageEngine,
) -> Result<Completion, Error> {
    execute_with(candidate, choice, feed, directory, engine, verify_envelope)
}

pub(crate) fn execute_with(
    candidate: Candidate,
    choice: Choice,
    feed: &impl ReleaseFeed,
    directory: &Path,
    engine: &mut impl ImageEngine,
    verify: Verify,
) -> Result<Completion, Error> {
    if choice == Choice::Decline {
        return Ok(Completion::Declined);
    }
    let current = feed.fetch_current().map_err(Error::Feed)?;
    if current != candidate.envelope {
        return Err(Error::Release(Failure::EnvelopeChanged));
    }
    let release = verify(&current).map_err(|error| Error::Release(Failure::InvalidRelease(error)))?;
    if !release.is_published_v2() {
        return Err(Error::Release(Failure::NotPublishedV2));
    }
    let guard = PreparationGuard::acquire(directory).map_err(Error::State)?;
    guard.check_with(&release, verify).map_err(Error::State)?;
    let attempt = outcome::begin_for(directory, &release).map_err(|error| Error::JournalUncertain { error, checked: None })?;
    // A failed or uncertain acceptance leaves the attempt fenced and makes no
    // engine calls. Neither a failed pull nor a restart may lower the floor.
    guard.record_with(&current, verify).map_err(Error::State)?;
    let checked = pull_verified(&release, engine);
    let terminal = match &checked {
        Ok(prepared) => outcome::Terminal::Prepared { verified_roles: prepared.verified_roles.clone() },
        Err(failure) => outcome::Terminal::Failed {
            verified_roles: failure.verified_roles.clone(),
            class: match failure.reason {
                Failure::PullFailed => outcome::FailureClass::PullFailed,
                Failure::ImageMismatch => outcome::FailureClass::ImageMismatch,
                Failure::InvalidRelease(_) => outcome::FailureClass::InvalidRelease,
                Failure::NotPublishedV2 => outcome::FailureClass::NotPublishedV2,
                Failure::EnvelopeChanged => outcome::FailureClass::EnvelopeChanged,
            },
        },
    };
    if let Err(error) = attempt.finish(terminal) {
        return Err(Error::JournalUncertain { error, checked: Some(checked) });
    }
    drop(guard);
    Ok(Completion::Attempted(checked))
}

#[cfg(test)]
mod tests;
