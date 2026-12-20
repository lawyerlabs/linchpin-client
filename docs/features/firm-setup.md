# Firm setup

Status: In development. Last updated 2026-12-20.

## Intended customer workflow

- **Manage the firm in the browser.** The administrator signs in to the
  firm's Linchpin browser application workspace over the firm's Tailscale network.
- **Keep deployment separate from access.** Provisioning the firm stack and
  enrolling it in the firm's tailnet are operator tasks, not alternate ways
  for staff to use Linchpin. The full onboarding workflow is not qualified.

## Limits

- **The Windows pilot is engineering evidence only.** The unsigned
  `v0.1.0-windows-synthetic-rc1` was for synthetic data. It is not a
  supported customer access path or a production installer.
- **Rehearsal evidence is not qualification.** Stage tests used
  synthetic releases, disposable containers and test doubles. They do
  not prove a live firm deployment.
- **The firm image build is a draft.** The image targets in
  `deploy/firm` are unqualified. Image builds and runtime have not
  been verified as a release.

## Records

- Progress: [native six-stage flow](../progress/2026-12-17-firm-setup-native-six-stage.md),
  [stage 1](../progress/firm-setup-stage-1.md),
  [stage 2 rehearsal](../progress/firm-setup-stage-2-rehearsal.md),
  [stage 3 preparation](../progress/2026-12-15-firm-stage-3-preparation.md),
  [stage 4 cutover rehearsal](../progress/2026-12-16-firm-stage-4-cutover-rehearsal.md)
- Code: [`apps/firm-setup`](../../apps/firm-setup/src/setup_wizard.rs),
  [`deploy/firm`](../../deploy/firm/README.md)

## Next

1. Verify firm deployment through first administrator sign-in over Tailscale
   with synthetic data.
2. Record which provisioning steps require an operator and which onboarding
   steps are available in the browser.
