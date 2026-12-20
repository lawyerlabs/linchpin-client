# Document signing

Status: In development. Last updated 2026-12-20.

## What a customer can do

- **Prepare a document on the firm's own machine.** The desktop app opens a
  PDF, shows its pages read-only, and lets staff add recipients and place
  signature fields. Opening, previewing, preparing, saving, reopening and
  cancelling upload nothing.
- **Save and reopen a draft.** A desktop draft stays on the device. Resume or
  discard it explicitly.
- **Send from the browser, once the firm sets it up.** Staff signed in to the
  firm's Linchpin Web server can save drafts there and send a reviewed request.
  Saved drafts are encrypted on the firm's server, and unsent drafts expire
  after 30 days. Send works only after the firm configures the hosted signing
  service and firm mail.
- **Confirm before anything goes out.** The sender must confirm the firm's
  configured destination. Recipient email addresses are checked before the
  request is sent. Nothing is sent until the sender chooses Send.
- **Know when an outcome is unclear.** If the signing service's reply is lost,
  the draft shows that the outcome is unknown. It is not sent again
  automatically, and staff can check its status later.

## Limits

- **The desktop app cannot send.** Its Send button is shown as not available.
  A `--development-signing` option exists only for loopback testing.
- **Browser sending needs setup.** Without the hosted signing service and firm
  mail, browser Send is refused with a clear error.
- **One signing order for several signers.** Sequential signing with more than
  one signer is refused. Up to 10 recipients can sign in any order.
- **Pages show only in the desktop app.** The web build, and the desktop app
  while a page loads or after it fails, show this notice instead: "Preview
  metadata only — PDF rendering is not available in this build".
- **Placement is not yet verified as page-accurate.** Check field positions
  before sending.
- **Browser sending is tested, not qualified.** Browser tests used synthetic
  documents, a test mail server and a stand-in for the signing service. They
  do not prove live delivery, signing or filing.
- **Provider credentials stay on the server.** The firm's server relays the
  request. The browser never holds the signing provider's credentials.

## Records

- Intent: [278 Sign PWA](../intent/278-sign-pwa.md)
- ADR: [0003 Shared signing service](../adr/linchpin/0003-shared-signing-service.md),
  [0008 API-only signing boundary](../adr/linchpin/0008-api-only-signing-licence-boundary.md),
  [0017 Sign PWA drafts](../adr/linchpin/0017-sign-pwa-drafts-and-recovery-ids.md)
- Spec: [Sign PWA](../specs/sign-pwa.md),
  [Sign draft ownership](../specs/sign-draft-ownership.md)
- Progress: [278 browser rehearsal](../progress/2026-12-15-278-sign-browser-synthetic.md),
  [278 browser Send through Linchpin Web](../progress/2026-12-15-278-sign-real-staff-browser.md),
  [phase 1 verification](../progress/2026-12-13-sign-phase1-verification.md),
  [preview render tests](../progress/sign-163-step4-tests.md)
- Code: [`apps/sign`](../../apps/sign/src/lib.rs),
  [browser Sign routes](../../services/linchpin-web/src/router/sign.rs),
  [firm relay](../../services/linchpin-web/src/firm_sign.rs),
  [draft store](../../services/linchpin-web/src/sign_drafts.rs)

## Next

1. Verify page-accurate field placement.
2. Qualify browser sending against a live signing service with synthetic data.
3. Make desktop Send available after an explicit, reviewed action.
