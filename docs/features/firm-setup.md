# Firm setup

Status: In development. Last updated 2026-12-20.

## What a customer can do

- **Run the synthetic pilot.** The only installer release is
  `v0.1.0-windows-synthetic-rc1` for Windows x64. It is unsigned and
  for synthetic test data only. It is not production-qualified.
- **Work through setup in stages.** The Windows launcher shows one
  stage at a time, in order: prerequisites, release check, image
  download, device, enrolment, stack, and administrator onboarding.
  A stage must pass before the next one opens. Going back re-checks
  the stage.
- **Check a release before installing it.** The setup tool verifies
  the signed release metadata and the exact image digests before any
  download or change.
- **Recover from bad saved state.** If saved state is incomplete or
  does not match, setup stops and shows recovery steps. It does not
  skip ahead.

## Limits

- **No production installer exists yet.** The pilot uses synthetic
  fixtures only. Do not use it with real client data.
- **Rehearsal evidence is not qualification.** Stage tests used
  synthetic releases, disposable containers and test doubles. They do
  not prove a live firm deployment.
- **The firm image build is a draft.** The image targets in
  `deploy/firm` are unqualified. Image builds and runtime have not
  been verified as a release.
- **Some checks stay unknown.** A missing check is shown as unknown,
  not as passed.

## Records

- Progress: [native six-stage flow](../progress/2026-12-17-firm-setup-native-six-stage.md),
  [stage 1](../progress/firm-setup-stage-1.md),
  [stage 2 rehearsal](../progress/firm-setup-stage-2-rehearsal.md),
  [stage 3 preparation](../progress/2026-12-15-firm-stage-3-preparation.md),
  [stage 4 cutover rehearsal](../progress/2026-12-16-firm-stage-4-cutover-rehearsal.md)
- Code: [`apps/firm-setup`](../../apps/firm-setup/src/setup_wizard.rs),
  [`deploy/firm`](../../deploy/firm/README.md)

## Next

1. Qualify the Windows installer on supported hosts.
2. Run a full synthetic end-to-end setup and record the result.
3. Publish a signed, production-qualified release.
