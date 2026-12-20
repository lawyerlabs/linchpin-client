# Document signing

Status: In development. Last updated 2026-12-20.

## What a customer can do

- **Prepare and send a request in the browser.** Staff connect through the
  firm's Tailscale network, then sign in to Linchpin browser application. They can save a
  draft on the firm's server and send a reviewed request.
  Saved drafts are encrypted on the firm's server, and unsent drafts expire
  after 30 days. Send works only after the firm configures the hosted signing
  service and firm mail.
- **Confirm before anything goes out.** The sender must confirm the firm's
  configured destination. Recipient email addresses are checked before the
  request is sent. Nothing is sent until the sender chooses Send.
- **Know when an outcome is unclear.** If the signing service's reply is lost,
  the draft shows that the outcome is unknown. It is not sent again
  automatically, and staff can check its status later.
- **Sign without joining the firm's network.** External signers use their
  signing link in a browser. It does not grant access to the staff workspace.

## Limits

- **Browser sending needs setup.** Without the hosted signing service and firm
  mail, browser Send is refused with a clear error.
- **One signing order for several signers.** Sequential signing with more than
  one signer is refused. Up to 10 recipients can sign in any order.
- **The browser preview is metadata only.** It shows "Preview metadata only —
  PDF rendering is not available in this build".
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
  [278 browser Send through Linchpin browser application](../progress/2026-12-15-278-sign-real-staff-browser.md),
  [phase 1 verification](../progress/2026-12-13-sign-phase1-verification.md)
- Code: [browser Sign routes](../../services/app/src/router/sign.rs),
  [firm relay](../../services/app/src/firm_sign.rs),
  [draft store](../../services/app/src/sign_drafts.rs)

## Next

1. Verify page-accurate field placement.
2. Qualify browser sending against a live signing service with synthetic data.
