# ADR 0017: Sign PWA drafts and mail in the firm stack, recovery IDs in the browser

**Status:** Proposed on 2026-12-15. Operator intent confirmed on 2026-12-15
([docs/intent/278-sign-pwa.md](../../intent/278-sign-pwa.md)). Auth and Sign
owner review applies to this decision and each implementing change.

**Amended (2026-12-31):** The guided setup's encrypted format 6 backup includes drafts,
outstanding requests with their send history, filed records and `draft.key`. Restoring resumes
from the saved state. Earlier backups did not include the drafts or outstanding requests.

**Amended (2026-12-26):** [ADR 0023](0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26) gives Auth and Sign one mail setting.

**Issues:** Epic #273 (internal).
Sign PWA #278 (internal).
Builds on [ADR 0014](0014-staff-browser-access.md) and
[ADR 0015](0015-firm-container-stack.md). Narrows two ADR 0014 rules and
reverses one ADR 0015 deferral, for Sign only. Specification: [docs/specs/sign-pwa.md](../../specs/sign-pwa.md).

## Context

The Sign PWA must keep a draft across a refresh, a closed tab and another
device. It must also recover the outcome of a Send after a refresh, so a
person never resends when the first Send may have gone through.

Two ADR 0014 rules block this:

- Decision 3: `staff-web` performs product calls for the browser and holds
  only the session check and per-request token. It stores no product data.
- Context and Decision 2: no credentials in browser storage, URLs or
  offline caches.

ADR 0015 §4 moves Signing to a Linchpin-operated API. If Signing
kept drafts, client PDFs would sit on Linchpin infrastructure before the
firm decides to send. The operator decided on 2026-12-15 that drafts stay
in the firm's own stack.

Under ADR 0015 Documenso sends every signing email, from one instance-wide
address. Documenso's v2 API cannot name the firm member who owns a request
as the sender: a shared team token shows the token creator or the team, and
no request field overrides that (research of 2026-12-15). The operator
decided on 2026-12-15 that signing email comes from the firm's own mail
server instead.

A test on the local Documenso (v2.22.0, synthetic data, 2026-12-15) showed:

- `distribute` with `meta.distributionMethod: "NONE"` and every
  `meta.emailSettings` flag false returns each recipient's `signingUrl` and
  sends no email, through to `COMPLETED`.
- With sequential signing, a later signer's link shows "not your turn"
  until the earlier signers finish. It then works.
- The audit log records `DOCUMENT_SENT` and each signature, but no email.
- The signed PDF, certificate and audit log download through the API.

## Decision

### 1. `staff-web` stores Sign drafts

This narrows ADR 0014 Decision 3 for Sign drafts only.

- `staff-web` stores each Sign draft, including the PDF, in its state
  directory in the firm stack. Nothing reaches the Linchpin API before Send.
- Drafts are encrypted at rest with a key that `staff-web` creates once
  with mode 0600. Saves are atomic.
- Each draft records its owner and the last actor. Every draft operation is
  admitted by the firm's Auth for the owner, as ADR 0015 §4 requires for
  `linchpin:sign:staff`.
- An accepted Send deletes the PDF. Unsent drafts expire 30 days after the
  last save. A deleted or expired draft cannot be recovered.
- `staff-web` still caches no allows and keeps no delegated token beyond
  one request. It stores no other product data.

### 2. The page may keep two IDs in `sessionStorage`

This narrows the ADR 0014 "no credentials in browser storage" rule for Sign.

- The Sign page may keep the 32-hex request ID and the draft ID in
  `sessionStorage`, so a refresh can recover a draft or a Send outcome.
- Neither ID authorises anything. Every read and write is admitted by Auth
  through `staff-web`. Knowing an ID gives no access.
- No PDF, package, reply or token goes in browser storage. The service
  worker caches no Sign route. URLs carry neither ID.
- Sign-out clears both IDs with the other workspace state.

### 3. The firm's mail server sends all Sign email

This reverses, for Sign, ADR 0015's deferral of firm SMTP.

- The Linchpin API distributes with `distributionMethod: "NONE"` and every
  Documenso email flag off. Documenso sends no Sign email.
- `staff-web` sends every Sign email through a sendmail-compatible
  executable, with the same contract as Auth's `email_delivery.executable`.
  The firm points it at its own mail server, for example with `msmtp`. The
  firm's mail configuration decides the `From` address. `Reply-To` is the
  owner's address from the firm's Auth.
- Sign is unavailable until mail is configured. The Linchpin mail relay
  (ADR 0015 §5) stays limited to Auth's three sign-in messages.
- `staff-web` sends:
  - the invitation to each signer whose turn it is;
  - the next invitation when a sequential signer finishes;
  - a reminder, when a staff member asks for one;
  - the completed PDF to every recipient and the owner;
  - a notice to the owner when a signer rejects or a request expires.
- Signing links are bearer credentials. The Linchpin API returns them to
  `staff-web` only, server to server, and reads them again from Documenso
  when asked. `staff-web` uses a link to build one message and keeps no
  copy. No link goes to the browser, a log, the journal or the outbox.
- Send has two steps. Dispatch is exactly once and follows ADR 0015 and
  #325. Mail is at least once: `staff-web` keeps an outbox in its state
  directory, retries failed messages and shows them to staff. A recipient
  may get the same invitation twice; nobody gets a second dispatch.
- The outbox records, for each message, the request ID, recipient, kind,
  time, result and the mail server's message ID. It is the firm's evidence
  of delivery, because Documenso's audit log records no email.

## Considered options

- **Drafts in Signing (Linchpin API).** Rejected: client PDFs would be on
  Linchpin infrastructure before Send (ADR 0015).
- **Drafts encrypted in the browser with a key Linchpin never holds.**
  Rejected for the first release: key recovery across devices is hard and
  adds work with no gain once drafts stay in the firm stack.
- **A new firm-side draft service.** Rejected: one more container, port and
  credential for data `staff-web` can hold with the same admission check.
- **Documenso sends, branded with the firm's name.** Rejected: the owner
  cannot be named as sender, and a firm domain needs Documenso's Enterprise
  email domains and firm DNS work.
- **Staff copy each link into their own email.** Rejected: no automatic
  next-signer or completion mail, no delivery record, and links pass
  through the clipboard.
- **Firm mail through the Linchpin relay.** Rejected: the relay would carry
  signing links and client names, and the mail would not come from the
  firm's own server.
- **No recovery IDs in the browser.** Rejected: after a refresh the page
  could not find a pending outcome, so the person could resend while the
  first Send is uncertain.

## Consequences

- `staff-web` gains a state directory, a draft key and expiry work.
- Losing the draft key makes locally saved Sign data unreadable. A current
  encrypted firm backup can recover the drafts, outstanding requests and filed records.
- Auth and Sign owner review is needed before the draft store merges.
- Each firm must configure outgoing mail before it can use Sign. Installers
  need a setup guide and a test-message action.
- `staff-web` polls the Linchpin API for open requests so it can send the
  next invitation and the completed copy. A stopped `staff-web` delays that
  mail; it does not lose it.
- Signer links still point to the Linchpin-hosted signer pages
  (ADR 0012 §7), a domain that is not the firm's. Mail filters and careful
  recipients may notice.
- Completed copies are mail attachments up to 10 MiB. Some mail servers
  refuse large messages. The outbox shows the failure.
- Losing the outbox loses the record of which emails were sent. It does
  not affect signing or the dispatch journal.
