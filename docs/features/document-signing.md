# Document signing

Status: In development. Last updated 2026-12-31. Nothing on this page is
released or proven on a live signing service.

## Activation

Sign sends documents to a signing service that LawyerLabs runs. A firm must
register before it can send.

**Registration is not open yet.** The page shows the form only when the approved
terms and privacy statement are set on the server. Until then it says "Free Sign
registration is not available yet."

1. Set up outgoing email on **Admin > Email**.
2. Open **Admin > Signing**. Enter the administrator email address.
3. Read the terms and privacy statement, and accept them. Select **Register for
   free Sign**.
4. LawyerLabs emails a six-digit code. Type it on the same page and select
   **Confirm**.

The code works once, for 15 minutes. The page shows how many tries are left.
After five wrong tries, select **Send a new code**. Use **Change email** if the
address is wrong. There is no activation link.

If **Admin > Signing** says that free Sign for the address is in use on another
computer, it can offer **Move to this computer**. The other installation then
cannot send new requests. Monthly use carries over.

**Turn off free Sign** stops new requests at once. Requests already sent can
still be signed, and signed records stay on the server.

A firm that was connected before 0.1.1 keeps working without registration.

## Monthly send allowance

The free plan has ten sends each month for the whole firm.

- One send is one request that the signing service accepts, with one PDF and
  up to 10 signers.
- The count resets at 00:00 UTC on the first day of the month. Linchpin shows
  the renewal date in your local time.
- A request that is cancelled, declined or expired still counts. An accepted
  request also counts if its invitation email then fails.
- A rejected request does not count. If the outcome of a send is unknown,
  Linchpin never sends it again by itself.
- To send a signer's invitation or a completed copy again does not count.
- At the limit, a new send is refused. **Admin > Signing** shows the renewal
  date. Requests already sent keep working, and saved records stay available.
- A paid Sign plan has no monthly limit.

## What a customer can do

- **Prepare and send a request in the browser.** Staff connect through the
  firm's Tailscale network, then sign in to Linchpin browser application. They can save a
  draft on the firm's server and send a reviewed request.
  Saved drafts are encrypted on the firm's server, and unsent drafts expire
  after 30 days. Send works only after the firm configures the hosted signing
  service and firm mail.
- **Choose a PDF that Sign can send.** The largest file is 10 MiB. Sign refuses
  a PDF with interactive form fields. Use a copy that shows the completed values
  on the page and has no fields. Sign does not change your original.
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
  the signed PDF, signing certificate page and audit log are stored encrypted
  on the firm's server. Staff download them from the Sign page and can delete a
  filed record. **Delete** asks first and cannot be undone. The draft owner is
  notified if a request is declined or expires.
- **Get completed copies by email.** Signers and the sender get separate
  messages, also when they use the same mailbox. Signers get the signed PDF
  only, because the audit log names the other signers and their email and
  network addresses. The sender gets the signed PDF, the signing certificate
  page and the audit log.
- **Follow up when files do not fit in an email.** One message can be at most
  16 MiB after encoding. Larger files are left out, and the message says so. A
  copy without all its files is incomplete: send the files to that person.
  Linchpin does not yet mark such a copy as incomplete.
- **Confirm the copy before the hosted service may erase its own.** After the
  three files are saved on the firm's server, Linchpin reads the signed PDF
  back and sends the service its fingerprint (SHA-256). If the service's copy
  differs, Linchpin keeps its files, fetches them again and, if they still
  differ, tells staff. A failed email does not stop confirmation. This build
  needs firm mail configured to start the filing worker.
- **Send your own requests.** Only the draft owner can send the request or
  use its signing mail actions. The owner is named as the sender and gets the staff copy.

## Limits

- **Sending for a colleague is not part of 0.1.1.** It may be considered later.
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

## Where records are kept, and for how long

| What | Where | How long |
|---|---|---|
| Signed PDF, signing certificate page, audit log | The firm's server, encrypted | Until staff delete them |
| Unsent drafts | The firm's server, encrypted | 30 days after the last save |
| PDF and signature images of a filed request | Signing service | Erased after the firm's server confirms the exact signed file |
| Signing record of a filed request (title, message, names, email and IP addresses, times, audit log) | Signing service | Erased 3 days after that confirmation |
| Declined, expired or cancelled request | Signing service | PDF and record erased 3 days after the firm's server gets the final status. If it never gets it, 30 days after the request ends |
| Completed request that the firm's server never confirms | Signing service | **Not erased** |
| Backups of the signing service | LawyerLabs | 7 days. If backups fail, the newest good backup is kept until a new one replaces it |
| Account, registration and audit records | LawyerLabs | Not decided |

A document that was uploaded but never sent, or a request that still waits with
no end date, is not erased by these rules. The service keeps random IDs, the
account, dates, status and hashes, so that the monthly count stays right.

**Erasure is not switched on yet.** Until it is, the signing service keeps the
documents and records.

## Keep your own backups

**Warning:** LawyerLabs cannot recover a signed document that your firm loses
after the signing service erases its copy. Back up your firm's server. An email
is a second copy, not a backup.

The [guided setup backup](../../deploy/compose/DESKTOP.md#back-up-and-restore)
has Sign drafts, requests that are not filed yet, and filed records, with the
key that opens them. It has only what was saved when the backup was made.

A restore of a backup with Sign data pauses Sign mail. See
[Sign mail after a restore](../../deploy/compose/DESKTOP.md#sign-mail-after-a-restore).

## The seal on signed PDFs

Before a firm’s first send, Linchpin shows this notice. The sender selects
**I have read this** to continue.

> Linchpin seals each completed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate. Do not use Sign for wills, powers of attorney or other documents that the law excludes. You decide whether an electronic signature suits each document.

The signed-copy email includes this shorter text.

> Linchpin seals the signed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate.

A PDF viewer can show a warning about a self-signed certificate.

## Privacy

LawyerLabs has not published terms or a privacy statement for Sign. This
section describes the design. It is not a privacy statement.

- To register a firm, LawyerLabs receives the administrator's email address,
  the installation's ID and credential, and the accepted terms version. It
  keeps the account status, dates, monthly use and records of account actions.
- To send a document, the signing service receives the PDF, the title and
  message, each signer's name and email address, and a random ID for the
  sender. It records signing times and IP addresses.
- The firm's own outgoing email sends invitations and completed copies.
- [Where records are kept](#where-records-are-kept-and-for-how-long) lists how
  long the signing service keeps documents and records.

## If something goes wrong

| What staff see | What to do |
|---|---|
| A completed copy went without all its files | Download them from **Filed records** and send them to that person. |
| Sign's copy is not the same as the saved one | Keep the saved files. Download and check them, then contact Linchpin. Do not delete the record. |
| The hosted copy is gone and Linchpin has no saved copy | Look in the completion emails and your backups. Contact Linchpin. |
| The monthly limit is reached | Send again on the date shown. Requests already sent keep working. |
| Linchpin refuses the PDF | Use a copy without interactive form fields, 10 MiB or smaller. |
| Sign is not ready or not available | See [Troubleshooting](../troubleshooting.md#sign). |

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
