# Document signing

Status: In development. Last updated 2026-12-31.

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
- **Send signers one at a time.** With a paid Sign plan, up to 10 signers can
  sign in order: each signer is invited only after the previous signer has
  signed. Signers may also sign in any order, which is available on every
  plan. A request already sent keeps moving even if the plan later lapses.
- **Follow a request after sending.** Staff can check the signing progress
  in the browser: who has signed, who is waiting for their turn, and whether
  a request is complete, declined, expired or cancelled.
- **Keep the signed record on the firm's server.** When signing completes,
  the signed PDF, signing certificate and audit log are stored encrypted on
  the firm's server. Staff download them from the Sign page and can delete a
  filed record. Each signer and the owner also receive a completed copy by
  email, and the owner is notified if a request is declined or expires.
- **Get the signing record by email too.** The owner's copy, and the copy for
  a colleague who sent the request, also carry the signing certificate and the
  audit log. Signers get the signed PDF only, because the audit log names the
  other signers and their email and network addresses. Files that do not fit
  in one email are left out, and the email says to find them in Linchpin.
- **Confirm the copy before the hosted service may erase its own.** After the
  three files are saved on the firm's server, Linchpin reads the signed PDF
  back and sends the service its fingerprint (SHA-256). If the service's copy
  differs, Linchpin keeps its files, fetches them again and, if they still
  differ, tells staff. Email does not start or stop this confirmation. While
  firm mail is off, filing and confirmation wait.
- **Send for a colleague.** A member an administrator has linked to a
  colleague can prepare and send requests owned by that colleague. The
  colleague stays the named sender.

## Limits

- **Browser sending needs setup.** Without the hosted signing service and firm
  mail, browser Send is refused with a clear error.
- **Sequential signing needs a paid Sign plan.** A sequential request with
  more than one signer is refused on other plans, and refused when the plan
  cannot be confirmed. Signers in any order are not limited this way.
- **The browser shows the PDF pages.** Staff place fields on them.
- **Placement is not yet verified as page-accurate.** Check field positions
  before sending.
- **Browser sending is tested, not qualified.** Browser tests used synthetic
  documents, a test mail server and a stand-in for the signing service. They
  do not prove live delivery, signing or filing. The hosted signing service
  still has to meet the lifecycle contract. Some checks ran on staging and
  found faults ([notice name](../progress/sign-notice-name.md),
  [token limit](../progress/sign-token-limit.md)). No staging run has
  qualified the full path.
- **Backup of filed records is not qualified.** The backup of the
  [guided setup](../../deploy/compose/DESKTOP.md#back-up-and-restore) includes
  filed records. It is manual and has no off-site copy. Other deployments have
  no backup of filed records. The provider copy must not be deleted.
- **Provider credentials stay on the server.** The firm's server relays the
  request. The browser never holds the signing provider's credentials.

## Keep your own backups

**Warning:** LawyerLabs cannot recover a signed document that your firm loses
after the hosted service erases its copy. Back up your firm's server. An email
is a second copy, not a backup.

Erasure is **not live yet**. When it is switched on, the hosted service will
erase its PDF after it accepts the firm's confirmation, and its signing record
3 days later. The confirmation itself erases nothing.

## The seal on signed PDFs

*Draft wording. Not approved, and not yet shown in the product.*

> Linchpin adds a seal to each signed PDF. The seal shows if the file is
> changed later. It uses Linchpin's own certificate, so Adobe Reader may warn
> that it cannot check the signature. Signers are identified only by the link
> sent to their email. Linchpin does not check who they are. Do not use Sign
> for wills, powers of attorney or other documents that the law excludes. You
> decide whether an electronic signature suits each document.

## Privacy

*Placeholder. LawyerLabs has not approved privacy or terms wording.*

> [PLACEHOLDER] To register for Sign, LawyerLabs receives the administrator's
> email address, the installation's ID and the accepted terms version. To send
> a document for signature, the signing service receives the PDF, the title and
> message, each signer's name and email address, and an ID for the sender.
> [PLACEHOLDER: retention periods. Erasure after filing is not live yet.]

## If something goes wrong

| What staff see | What to do |
|---|---|
| Sign's copy is not the same as the saved one | Keep the saved files. Download and check them, then contact Linchpin. Do not delete the record. |
| The hosted copy is gone and Linchpin has no saved copy | Look in the completion emails and your backups. Contact Linchpin. |
| The monthly limit is reached | Send again on the date shown. Requests already sent keep working. |
| Sign is not ready | An administrator checks **Admin > Email**, then the Sign setup. |

## Records

- Intent: [278 Sign PWA](../intent/278-sign-pwa.md)
- ADR: [0003 Shared signing service](../adr/linchpin/0003-shared-signing-service.md),
  [0008 API-only signing boundary](../adr/linchpin/0008-api-only-signing-licence-boundary.md),
  [0017 Sign PWA drafts](../adr/linchpin/0017-sign-pwa-drafts-and-recovery-ids.md),
  [0024 Browser Sign completion lifecycle](../adr/linchpin/0024-browser-sign-completion-lifecycle.md),
  [0025 Sequential signing paid-tier gate](../adr/linchpin/0025-sequential-signing-paid-tier-gate.md)
- Spec: [Sign PWA](../specs/sign-pwa.md),
  [Sign draft ownership](../specs/sign-draft-ownership.md),
  [Sign completion lifecycle](../specs/sign-completion-lifecycle.md)
- Progress: [278 browser rehearsal](../progress/2026-12-15-278-sign-browser-synthetic.md),
  [278 browser Send through Linchpin browser application](../progress/2026-12-15-278-sign-real-staff-browser.md),
  [phase 1 verification](../progress/2026-12-13-sign-phase1-verification.md),
  [completion lifecycle browser and tests](../progress/2026-07-14-sign-completion-lifecycle-browser-and-tests.md)
- Code: [browser Sign routes](../../services/app/src/router/sign.rs),
  [firm relay](../../services/app/src/firm_sign.rs),
  [draft store](../../services/app/src/sign_drafts.rs),
  [background poller](../../services/app/src/sign_poller.rs),
  [filed-record store](../../services/app/src/sign_records.rs)

## Next

1. Verify page-accurate field placement.
2. Land the hosted signing-service lifecycle contract in `linchpin-ops`
   (signer status, turn checks, artifacts).
3. Qualify the full path on the hosted staging stack with synthetic data
   (at least two sequential signers), then claim release on what that run
   proves.
