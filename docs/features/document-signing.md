# Document signing

Status: In development. Last updated 2026-12-20.

## What a customer can do

- **Prepare a document locally.** Open a PDF and prepare it on the
  firm's own machine. Loading, preparing, previewing, saving locally,
  reopening and cancelling upload nothing.
- **Save and reopen a local draft.** A draft stays on the device.
  Resume or discard it explicitly.
- **Check the document before doing anything else.** The desktop app
  shows the PDF pages, read-only, with the file name, size and digest.

## Limits

- **Send is unavailable.** The current build cannot send a signing
  request. No hosted signing service is available in this build.
- **Pages show only in the desktop app.** The web build, and the desktop
  app before a page loads or after a page fails, show this notice
  instead: "Preview metadata only — PDF rendering is not available in
  this build".
- **Placement is not proven page-accurate.** The current controls do
  not establish page-accurate placement, recipient email validation or
  a configured firm filing destination.
- **Browser work is a rehearsal, not a release.** Synthetic browser
  tests used test doubles for the signing service. They do not prove
  live delivery, signing or filing.
- **Provider credentials stay server-side.** The client does not hold
  them. This build does not use them.

## Records

- Intent: [278 Sign PWA](../intent/278-sign-pwa.md)
- ADR: [0003 Shared signing service](../adr/linchpin/0003-shared-signing-service.md),
  [0008 API-only signing boundary](../adr/linchpin/0008-api-only-signing-licence-boundary.md),
  [0017 Sign PWA drafts](../adr/linchpin/0017-sign-pwa-drafts-and-recovery-ids.md)
- Spec: [Sign PWA](../specs/sign-pwa.md),
  [Sign draft ownership](../specs/sign-draft-ownership.md)
- Progress: [278 browser rehearsal](../progress/2026-12-15-278-sign-browser-synthetic.md),
  [phase 1 verification](../progress/2026-12-13-sign-phase1-verification.md),
  [preview render tests](../progress/sign-163-step4-tests.md)
- Code: [`apps/sign`](../../apps/sign/src/lib.rs)

## Next

1. Verify page-accurate field placement.
2. Make Send available only after an explicit, reviewed action.
3. Qualify invitation delivery, signing and filing with synthetic data.
