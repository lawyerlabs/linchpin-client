# Document signing

Status: In development. Last updated 2026-12-31. Nothing on this page is
released or proven on a live signing service.

## Activation

Sign sends documents to a signing service that LawyerLabs runs. A firm must
activate it first.

**This build has no registration screen.** A new installation cannot activate
Sign in the browser yet. Its Sign page says that Sign is not available. A firm
that LawyerLabs connected by hand before this version keeps working.

The decided design is this. The screen is not built, and no full test has run.

1. An administrator enters an email address on **Admin > Signing** and accepts
   the terms.
2. LawyerLabs emails a six-digit code.
3. The administrator types the code in Linchpin. The code works once, for 15
   minutes. After five wrong tries, a new code is needed.

There is no activation link and no web page. The firm also needs outgoing email
(**Admin > Email**) before it can send.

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
- At the limit, a new send is refused. Requests already sent keep working, and
  saved records stay available.
- A paid Sign plan has no monthly limit.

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
  the signed PDF, signing certificate page and audit log are stored encrypted
  on the firm's server. Staff download them from the Sign page and can delete a
  filed record. The sender is notified if a request is declined or expires.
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
  differ, tells staff. Email does not start or stop this confirmation. While
  firm mail is off, filing and confirmation wait.
- **Send for a colleague. This does not work in this build.** The design lets
  a member an administrator has linked to a colleague prepare and send requests
  owned by that colleague. Linchpin refuses that send, and no screen offers the
  choice of colleague. The person who sends a request is named in it and gets
  the staff copy.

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
has the filed records. **It does not have Sign drafts, or requests that are not
filed yet.** A restored server does not file a request that was not filed when
the backup was made.

## The seal on signed PDFs

This is the notice for a firm before its first send. *The wording is approved
for now. It is still a draft until publication review. The product does not
show it yet.*

> Linchpin seals each completed PDF so you can detect later changes. The seal uses Linchpin's own self-signed certificate. Adobe Reader may show a warning about the seal. Signers use a link sent to their email address. Linchpin does not check their identity. Do not use Sign for wills, powers of attorney or other documents that the law excludes. You decide whether an electronic signature suits each document.

The signed-copy email is to carry a shorter text about the seal. It does not do
so yet.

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
