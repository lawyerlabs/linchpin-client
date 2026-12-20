//! Verified resume for durable preparation artifacts.
//!
//! Some preparation steps write a durable artifact — a service credential, the
//! Web configuration or the imported firm licence — and cannot simply be run
//! again: a helper issues create-only, or rewrites a file an interrupted run
//! already produced. `staff_journal` records intent before such a step, so a
//! retry can tell "not begun" from "begun, outcome unknown"; where the outcome
//! is unknown, this module decides what to do.
//!
//! The policy is: reuse an existing artifact byte-for-byte only after the seam
//! has confirmed it is bound to the expected audience and product installation
//! and answers a live status check; create it only when nothing is present; and
//! otherwise stop and leave the file untouched. The seam performs the live
//! verification (Auth or a helper); the decision lives here so it is tested
//! without Docker or Windows.
//!
//! `staff_pilot` (Windows only) consults this at a `*Started`/`*Persisted` gap
//! through [`PilotSeam`]; see
//! `docs/progress/2026-12-18-t04a3-credential-resume.md`.

/// One durable artifact a non-idempotent preparation step writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Artifact {
    /// `/fixture/web.credential`, audience `linchpin:app:session`.
    WebCredential,
    /// `/fixture/sign.credential`, audience `linchpin:sign:management`.
    SignCredential,
    /// `/fixture/share.credential`, audience `linchpin:share:management`.
    ShareCredential,
    /// `/fixture/web.json`, bound to the installation and deployment ids.
    WebConfiguration,
    /// `/fixture/firm.credential`, the imported licence. Never rewritten.
    LicenceCredential,
}

impl Artifact {
    /// Every durable boundary, for exhaustive tests and iterating a plan.
    pub const ALL: [Artifact; 5] =
        [Artifact::WebCredential, Artifact::SignCredential, Artifact::ShareCredential, Artifact::WebConfiguration, Artifact::LicenceCredential];
}

/// What the seam found at the artifact's target path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    /// Nothing is present; the step has not produced its artifact.
    Missing,
    /// The artifact is present and confirmed: bound to the expected audience and
    /// product installation, and passing a live status check.
    Verified,
    /// Present but conflicting or unverifiable — a different binding, malformed
    /// contents, or a failed live check. The file must be preserved.
    Conflict,
}

/// The action to take for one artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing is present, so the step may create its artifact. Creation is
    /// create-only, so it can never overwrite an existing file.
    Create,
    /// The existing artifact is confirmed and is reused byte-for-byte.
    Reuse,
    /// The existing artifact is preserved and the run stops.
    FailClosed,
}

/// The decision for one observed artifact. Only [`Observation::Verified`]
/// permits reuse; anything present but not confirmed fails closed.
pub fn decide(observation: Observation) -> Decision {
    match observation {
        Observation::Missing => Decision::Create,
        Observation::Verified => Decision::Reuse,
        Observation::Conflict => Decision::FailClosed,
    }
}

/// The live verification a pure decision cannot perform: checking an existing
/// credential's audience and product-installation binding against Auth, parsing
/// and matching the Web configuration, or confirming the imported licence still
/// accepts the current deployment and origin. Implementations are the only place
/// that talks to a service; [`decide`] never does.
pub trait Seam {
    fn observe(&self, artifact: Artifact) -> Observation;
}

/// The staff pilot's seam, which fails closed for every artifact. No
/// prepare-time verifier exists yet: Auth is not running while preparation runs,
/// firm Setup has no verify CLI and no auth-client dependency, and T04a.3 permits
/// reuse only after verification. Observing `Conflict` therefore preserves every
/// existing artifact and refuses to reuse or overwrite an unverified one —
/// deliberately honest, not a placeholder that reports success. Upgrade path:
/// replace `observe` with a real Auth status check or helper verification
/// (mapping its result to `Observation`) when one exists; the decision stays here.
pub(crate) struct PilotSeam;

impl Seam for PilotSeam {
    fn observe(&self, _artifact: Artifact) -> Observation {
        Observation::Conflict
    }
}

/// Why a resume stopped. `Conflict` preserves the existing file and names the
/// artifact the operator must resolve by hand; `Operation` is a failed creation a
/// retry may resolve.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Conflict(Artifact),
    Operation,
}

/// Resume one artifact: observe it through the seam, then reuse, create or stop.
/// `create` runs only when nothing is present, so an existing file is never
/// overwritten; on conflict it is preserved and no creation is attempted.
pub fn resume(seam: &impl Seam, artifact: Artifact, create: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    match decide(seam.observe(artifact)) {
        Decision::Reuse => Ok(()),
        Decision::Create => create(),
        Decision::FailClosed => Err(Error::Conflict(artifact)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A seam that returns one scripted observation and counts its calls.
    struct FakeSeam {
        observation: Observation,
        observed: Cell<u32>,
    }

    impl FakeSeam {
        fn new(observation: Observation) -> Self {
            Self { observation, observed: Cell::new(0) }
        }
    }

    impl Seam for FakeSeam {
        fn observe(&self, _artifact: Artifact) -> Observation {
            self.observed.set(self.observed.get() + 1);
            self.observation
        }
    }

    #[test]
    fn decide_reuses_only_a_verified_artifact() {
        assert_eq!(decide(Observation::Missing), Decision::Create);
        assert_eq!(decide(Observation::Verified), Decision::Reuse);
        assert_eq!(decide(Observation::Conflict), Decision::FailClosed);
    }

    #[test]
    fn every_missing_boundary_is_created_once() {
        for artifact in Artifact::ALL {
            let seam = FakeSeam::new(Observation::Missing);
            let created = Cell::new(0);
            let result = resume(&seam, artifact, || {
                created.set(created.get() + 1);
                Ok(())
            });
            assert_eq!(result, Ok(()), "{artifact:?}");
            assert_eq!(seam.observed.get(), 1, "{artifact:?}");
            assert_eq!(created.get(), 1, "{artifact:?}");
        }
    }

    #[test]
    fn every_verified_boundary_is_reused_without_creating() {
        for artifact in Artifact::ALL {
            let seam = FakeSeam::new(Observation::Verified);
            let created = Cell::new(0);
            let result = resume(&seam, artifact, || {
                created.set(created.get() + 1);
                Ok(())
            });
            assert_eq!(result, Ok(()), "{artifact:?}");
            assert_eq!(created.get(), 0, "{artifact:?}");
        }
    }

    #[test]
    fn every_conflicting_boundary_is_preserved_byte_for_byte() {
        for artifact in Artifact::ALL {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("artifact");
            std::fs::write(&path, b"existing-bytes").unwrap();
            let seam = FakeSeam::new(Observation::Conflict);
            let created = Cell::new(0);
            let result = resume(&seam, artifact, || {
                created.set(created.get() + 1);
                std::fs::write(&path, b"regenerated").unwrap();
                Ok(())
            });
            assert_eq!(result, Err(Error::Conflict(artifact)), "{artifact:?}");
            assert_eq!(created.get(), 0, "{artifact:?}");
            assert_eq!(std::fs::read(&path).unwrap(), b"existing-bytes", "{artifact:?}");
        }
    }

    #[test]
    fn a_failed_creation_is_reported_once() {
        let seam = FakeSeam::new(Observation::Missing);
        let created = Cell::new(0);
        let result = resume(&seam, Artifact::WebCredential, || {
            created.set(created.get() + 1);
            Err(Error::Operation)
        });
        assert_eq!(result, Err(Error::Operation));
        assert_eq!(created.get(), 1);
    }

    #[test]
    fn the_pilot_seam_fails_closed_for_every_artifact() {
        // With no live verifier, the pilot must never report `Missing` (which
        // would create) or `Verified` (which would reuse): every artifact is
        // unverifiable and is preserved.
        for artifact in Artifact::ALL {
            assert_eq!(PilotSeam.observe(artifact), Observation::Conflict, "{artifact:?}");
        }
    }
}
