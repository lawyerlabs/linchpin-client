# Sign completion lifecycle: several signers, completion, filing and delivery

Back-end specification for browser Sign after Send. Decision:
[ADR 0024](../adr/linchpin/0024-browser-sign-completion-lifecycle.md).
It extends the [Sign PWA specification](sign-pwa.md). Where the two differ,
this document governs.

State checked on 2026-12-20 against `origin/dev` at `f3b346d` (this repository),
`lawyerlabs/linchpin-dev` branch `linchpin-apps-dev` at `c674971c0` (hosted
signing service, private; it has since moved unchanged to
`lawyerlabs/linchpin-ops`), and
the pinned Documenso v2.22.0 test image (`sha256:f9976d21…`), whose published
`/api/v2/openapi.json` was read without a credential.

Companion documents:

- Private hosted-service specification:
  [`docs/specs/signing-lifecycle-contract.md`](https://github.com/lawyerlabs/linchpin-ops/blob/main/docs/specs/signing-lifecycle-contract.md)
  in `lawyerlabs/linchpin-ops`. It says how the hosted service meets the
  contract in [Hosted API contract](#hosted-api-contract) below.
- Private delivery qualification plan:
  [`deploy/staging/sign-delivery-qualification.md`](https://github.com/lawyerlabs/linchpin-ops/blob/main/deploy/staging/sign-delivery-qualification.md)
  in `lawyerlabs/linchpin-ops`.

The hosted services (signing API and licensing authority) and their deployment
live in `lawyerlabs/linchpin-ops`, branch `main`.

## Problem

This section and the starting point describe `dev` on 2026-12-20, before the work.
On 2026-12-26 the first four gaps below and the sweep defect are fixed in the code.
Live delivery is still not proven. See also [Known gaps](#known-gaps).

A member can send a request to one signer, or to several signers in any order.
After the first invitations, nothing happens:

- A request with several signers in order is refused.
- Nobody is told that signing is done.
- The firm keeps no signed document. The only copy is at the provider.
- A clerk cannot send for the lawyer they work for.
- Live delivery is not proven.

## Starting point (verified)

| Area | What exists | Where |
|---|---|---|
| Drafts | Encrypted draft store; owner and last actor; 30-day sweep | `services/app/src/sign_drafts.rs` |
| Send | Admission, effect and disclosure checks; request ID journal; `outcome_unknown` block; accepted Send removes the PDF | `services/app/src/router/sign.rs` |
| Sequential signing | Refused when there is more than one recipient (`sequential_unavailable`) | `mailboxes()` in `router/sign.rs` |
| Invitations | One-shot slot per recipient (max 10); `accepted`, `failed`, `uncertain`; manual "Send again" | `deliver()`, `sign_mail.rs` |
| Background work | Hourly draft sweep only | `services/app/src/main.rs` |
| Hosted transport | Send, status, destination, recipient list, one recipient link | `services/app/src/firm_sign.rs` |
| Hosted routes | The above, plus `GET /v1/submissions/{id}/download` (signed PDF, not called by the firm stack) | `services/signing/firm.go` (private) |
| Hosted recipient read | Returns `send_status` only, not signing status | `firm.go`, `documenso.go` (private) |
| Owner and actor | Hosted service accepts `X-Linchpin-Owner` and `X-Linchpin-Actor`; the firm stack does not send them | `firm.go` (private) |
| Auth | `sign.submission.*` are owner-only; `sign.draft.*` honour administrator-made member links (policy version 3) | `services/auth/src/store/admission.rs` |
| Mail | Plain-text invitation; `linchpin-sendmail` can build one message with one attachment (16 MiB message cap) | `sign_mail.rs`, `crates/sendmail` |
| Filing | A destination ID and display name only | hosted firm config |
| Firm backup | Fixture-only library; no backup of live state | `deploy/firm/backup/README.md` |

Provider facts from the pinned OpenAPI document:

- Envelope `status`: `DRAFT`, `PENDING`, `COMPLETED`, `REJECTED`, `CANCELLED`.
- Recipient `signingStatus`: `NOT_SIGNED`, `SIGNED`, `REJECTED`; also
  `signedAt`, `rejectionReason`, `expiresAt`, `expired`.
- `GET /envelope/{id}/certificate/download` and
  `GET /envelope/{id}/audit-log/download` return PDFs.
- `GET /envelope/item/{id}/download?version=signed` returns the signed PDF.
- The API has no webhook routes.

The published document is a candidate, not proof. The qualification run proves
each behaviour this specification relies on.

### Defect found

`DraftStore::sweep_expired` removes a draft 30 days after its last save, even
when the draft holds an `Accepted` or `OutcomeUnknown` submission. That removes
the uncertain-send block and the invitation markers. A signing job that runs for
more than 30 days would lose its state. [Store changes](#store-changes) fixes
this. It is the first PR in the [delivery plan](#delivery-plan).

## Scope

In scope:

1. Sequential signing with up to 10 signers.
2. Next-signer invitations, sent when the earlier signer has signed.
3. Progress for each signer, shown to staff.
4. Completion: file the signed PDF, the signing certificate and the audit log
   in the firm stack.
5. Completed-copy email to each signer, and one staff copy to the sender, who is
   also the owner.
6. Owner notice when a signer declines or a link expires.
7. Staff list, download and delete filed records.
8. Linked members send and follow requests for a colleague. **Deferred: not part
   of 0.1.1.**
9. The hosted contract changes that these need.
10. Live delivery qualification on the hosted staging stack.

Out of scope: outside document systems; owner approval before a linked member
sends; automatic reminders; cancelling a sent request; changing recipients after
Send; more than one filing destination; off-site backup; provider retention
(how long the hosted service keeps envelopes after filing; Linchpin deletes
nothing at the provider); moving code into
`ee/` or `linchpin-libs`; the desktop Sign app.

## Lifecycle

### Request states (firm stack)

| State | Meaning | Next |
|---|---|---|
| `draft` | No submission | `sending` |
| `outcome_unknown` | Send left the firm stack; answer unknown | `in_progress`, `not_sent`, `rejected` (only from hosted evidence) |
| `not_sent` / `rejected` | Hosted service did not accept | `draft` (edit and send again) |
| `in_progress` | Accepted; at least one signer has not signed | `completed`, `declined`, `expired`, `cancelled` |
| `completed` | Provider reports the envelope complete | `filed` |
| `filed` | Artifacts stored and verified | closed |
| `declined` | A signer declined | closed |
| `expired` | A signer's link expired before signing | closed |
| `cancelled` | Envelope cancelled at the provider (not by Linchpin) | closed |

`completed` is a short state. The poller moves it to `filed` as soon as the
artifacts verify. If filing keeps failing, the request stays `completed` and
staff see "Signed; not yet filed".

### Signer states

| State | Meaning |
|---|---|
| `waiting` | Sequential, and an earlier signer has not signed |
| `pending` | May sign now; has not signed |
| `signed` | Signed (`signed_at` known) |
| `declined` | Declined |
| `expired` | Link expired before signing |

Each signer also has an invitation mail state: `not_sent`, `accepted`, `failed`
or `uncertain`. `accepted` means the mail server took the message. It does not
prove delivery to the mailbox.

## Firm stack design

All new code goes in `services/app/`, outside `ee/` (ADR 0024 decision 8).

### Store changes

1. **Sweep.** `sweep_expired` removes a draft only when it has no submission,
   or its submission is `not_sent` or `rejected`, and its last save is 30 days
   old. A closed request that was not filed (`declined`, `expired`, `cancelled`)
   is removed 30 days after it closed. A request in `outcome_unknown`,
   `in_progress`, `completed` or `filed` is never removed by the sweep.
2. **Send snapshot.** At Send, the submission records, encrypted with the draft
   key: the owner's display name and Reply-To mailbox from Auth, the sender
   (actor) user ID, display name and mailbox, the document title, the firm
   name (empty if the firm has none), the filled
   invitation subject and message, the signing order, and each signer's name and mailbox. Background
   work uses only this snapshot. It never reads a browser session.
3. **Mail ledger.** Replace the fixed `invitations` array with a ledger of
   entries keyed by `(kind, slot)`:
   - `invitation`, slot 0–9 (one per signer);
   - `completed_copy`, slot 0–9 for signers, `owner`, and `sender`. The staff
     copy uses `owner`. The code also has `sender`, which it uses only when the
     sender's mailbox differs from the owner's. A current send does not produce
     that case;
   - `owner_notice`, one per closing event (`declined`, `expired`, `cancelled`).

   Each entry holds `reserved_at`, `attempts`, `outcome`
   (`accepted`, `failed`, `uncertain`) and `finished_at`. It holds no link and no
   message body. An older record's `invitations` array reads as `invitation`
   entries; the store writes the new form on its next change.
4. **Signer progress.** The submission holds the last hosted progress for each
   slot (state, `signed_at`) and the time of the last check that the hosted
   service answered with a recipient list.
5. **Fault.** The submission holds `recipients_mismatch` or `filing_failed`, and
   the number of filing attempts that failed in a row. Older records have neither.
6. **Copies to send.** The submission holds `copies_pending`. The write that
   moves a request to `filed` sets it. The poller clears it when each person has
   a `completed_copy` entry. A request filed by an earlier version does not have
   it.

### Background poller

One task in `linchpin-app`, beside the draft sweep.

- It reads submissions in `outcome_unknown`, `in_progress` and `completed`, and
  `filed` submissions with `copies_pending`.
- Interval: 90 to 150 seconds, chosen for each cycle. It does not back off after a
  hosted failure. One request at a time per firm stack.
- `outcome_unknown`: it calls the existing status read. It moves the request
  only on hosted evidence, as the status route does now. It never sends again.
- `in_progress`: it calls `GET /v1/submissions/{id}/recipients` and stores the
  result. Then:
  - for each signer that is now `pending` and has no `invitation` entry, it
    fetches that signer's link and sends the invitation (see
    [Next-signer invitations](#next-signer-invitations));
  - on envelope `completed`, it moves the request to `completed`;
  - on `declined`, `expired` or `cancelled`, it closes the request and sends
    the notice to the owner.
- `completed`: it files the record, moves the request to `filed` with
  `copies_pending`, then sends the completed copies.
- `filed` with `copies_pending`: it sends each completed copy that has no ledger
  entry, with the signed PDF from the filed record. See
  [Completed copies](#completed-copies).

**Authority.** The poller has no session and makes no Auth check. It may only:
read hosted state for an accepted request; send an invitation or a completed
copy to an address in the Send snapshot; send the owner the owner notice; and file the record under the owner. It never sends a new request to
the hosted service, never changes recipients, and never sends to any other
address. A user's Auth state does not stop it. Stopping a request is out of
scope.

### Next-signer invitations

- Parallel: unchanged. All invitations go at Send.
- Sequential: at Send, only signer 1 gets an invitation. The poller sends
  signer N's invitation when the hosted service reports signer N as `pending`.
- The firm stack checks that the hosted recipient list matches the Send
  snapshot by order and mailbox before it sends any invitation, as `deliver()`
  does now. On a mismatch it sends nothing and writes a log line.
- The hosted service refuses a link for a signer who is `waiting`
  (`409 not_your_turn`). The firm stack treats that as "try later", not as a
  failure. `409 not_in_progress` makes the next poll read the new state.
- `mailboxes()` stops refusing sequential signing.

### Mail

New messages, all plain text with `Reply-To` set to the owner, through the
firm mail setting (`mail_file`, or the earlier `sign.mail`):

| Kind | To | Content | Attachment |
|---|---|---|---|
| Invitation (unchanged) | Signer | Snapshot subject and message, link, safety text | — |
| Next-signer invitation | Signer N | Same as invitation | — |
| Completed copy | Each signer, and the sender (also the owner) | Title, firm (no line if the firm has no name), owner, last signing time (no line if a signer's time is unknown) | Signed PDF, if the message fits the 16 MiB cap; otherwise a line telling the reader to ask the owner. The staff copy also has the signing certificate page and audit log, if they fit |
| Owner notice | Owner | Title, which signer, what happened (declined, expired, cancelled) | — |

Retry rules:

- Reserve the ledger entry before the message goes to the transport. A
  restart never sends a reserved entry again by itself.
- A `failed` invitation (the transport refused before acceptance) is retried by
  the poller 5, 15 and 60 minutes after the last attempt, then stays `failed`.
  The poller does not retry completed copies and owner notices.
- `uncertain` (deadline passed after the message may have been accepted) is
  never retried by itself.
- Staff may send a `failed` or `uncertain` message again from `/app/sign`.
  For `uncertain`, the page warns that the reader may get two copies, and the
  request must say `"confirm_duplicate": true`.
- Staff may send a completed copy or an owner notice again after any result,
  also `accepted`, with the same confirmation. The reply is a success only when
  the mail server accepted the message. If not, it is 503 `mail_failed` or
  `mail_uncertain`. An `accepted` invitation is never sent again.
- No link, message body or PDF goes to a log, the ledger or a browser reply.

The completed-copy template and owner-notice templates are English, with
English as the translation key. The firm's invitation subject and message
settings do not apply to them.

### Completed copies

- A stop loses no copy: the next poll sends each copy that has no entry. It does
  not file the record again.
- A copy that has an entry is never sent again by the poller. This includes an
  entry with no result, which a stop during a send leaves.
- If the filed record is missing or cannot be read, the poller sends no copy and
  clears `copies_pending`.
- **Older requests.** A request filed by an earlier version has no
  `copies_pending`, so the poller sends it no mail. If a person there has no
  accepted copy, staff see `copy_not_sent` and decide.
- **Restored records.** A backup has filed records, but no drafts and no ledger.
  The poller works only from drafts, so a restored record causes no mail.

### Filed records

- A record is stored under `<state_dir>/records/<request_id>/`:
  `meta.bin`, `signed.bin`, `certificate.bin`, `audit-log.bin`. Each file uses
  the draft record format and key (`version ‖ nonce ‖ AES-256-GCM`), with
  `<request_id>/<file name>` as associated data. Writes are atomic.
- The poller downloads each artifact, checks the hosted
  `x-sign-artifact-sha256` header against its own SHA-256 of the bytes, and
  writes the three artifact files. It writes `meta.bin` last. A record without
  a readable `meta.bin` does not exist. Filing again after a crash writes the
  same files and is safe.
- `meta.bin` holds: request ID, owner, sender, title, signing order, each
  signer's name, mailbox and `signed_at`, completion time, filing time, and
  each artifact's SHA-256. `signed_at` is the time the hosted service reported.
  `completed_at` is empty: the hosted service gives no completion time. A record
  filed by an earlier version has the filing time in `completed_at` and no
  `signed_at`. Linchpin does not rewrite it.
- Limit: 16 MiB per artifact.
- When `meta.bin` is written, the request moves to `filed`. The draft file stays.
  If a stop comes between these two steps, the next poll keeps the written record
  and only moves the request.
- No automatic expiry. A delete removes the directory and writes an audit line
  with owner, actor and request ID.
- The provider copy is not deleted by Linchpin. The guided setup's manual backup
  includes filed records and `draft.key`. While the firm backup is not
  qualified, the provider copy must stay. The feature page must say this.

### Acting for a colleague

**Deferred: not part of 0.1.1 (decided 2026-12-31).** This section is a record
of the design. Auth has the policy below. The app refuses a submission whose
owner is not the signed-in user. Each person sends their own requests.

Auth (policy version 4, operator review before merge):

- `sign.submission.send` becomes `mutation_user_all` and `sign.submission.read`
  becomes `read_user_all`. Both then use the member-link check that the draft
  operations use, with the owner as target user.
- New operations on audience `linchpin:sign:staff`:
  - `sign.record.list`: `read_user_all`, target `sign_installation`;
  - `sign.record.read`: `read_user_all`, target `sign_record` (also covers
    download);
  - `sign.record.delete`: `mutation_user_all`, target `sign_record`.
- The staff operations contract and its tests change with the policy version.

Firm stack:

- `send`, `status`, `invitations` and the record routes take the owner from the
  stored draft or record, not from the session. They pass the owner as the
  Auth target. The `existing.owner != user` refusal in `send` is removed.
- Every hosted call uses `x-linchpin-user: <owner>`, so hosted lookups stay
  scoped to the owner's journal. The send `POST` also carries
  `x-linchpin-owner: <owner>` and `x-linchpin-actor: <session user>`.
- Invitations and copies name the owner. The Send snapshot records the sender.

### Browser API

Existing routes keep their current replies. Changes, all with the existing
same-origin, CSRF, `no-store` and body-limit rules:

| Route | Change |
|---|---|
| `GET /app/sign/api/drafts?owner=` | Lists requests by state as well as drafts |
| `GET /app/sign/api/drafts/{id}/status` | Adds a `lifecycle` object (below). Reads local state only; never calls the hosted service except for `outcome_unknown`, as now |
| `POST /app/sign/api/drafts/{id}/invitations` | Optional body `{"kind": "invitation" \| "completed_copy" \| "owner_notice", "slot": …, "confirm_duplicate": bool}`. An empty body keeps today's meaning |
| `GET /app/sign/api/records?owner=` | New. Lists filed records the caller may read |
| `GET /app/sign/api/records/{id}` | New. Record metadata |
| `GET /app/sign/api/records/{id}/{kind}` | New. `kind` is `signed`, `certificate` or `audit-log`. `application/pdf`, `Content-Disposition: attachment`, `no-store` |
| `DELETE /app/sign/api/records/{id}` | New. Needs `{"confirm": true}` |

`lifecycle` object:

```json
{
  "state": "in_progress",
  "signing_order": "sequential",
  "checked_at": "2026-12-20T15:04:05Z",
  "signers": [
    {"slot": 0, "name": "…", "email": "…", "state": "signed", "signed_at": "…", "invitation": "accepted"},
    {"slot": 1, "name": "…", "email": "…", "state": "pending", "signed_at": null, "invitation": "uncertain"}
  ],
  "completed_copies": "pending",
  "unsent_copies": [],
  "record_id": null,
  "attention": null
}
```

`attention` is `null` or one code. The Sign page shows plain text for each code,
with the next step for staff.

| Code | When it is set | When it clears |
|---|---|---|
| `recipients_mismatch` | The hosted recipient list differs from the Send snapshot | A later check matches |
| `filing_failed` | 3 filing attempts in a row did not finish | The record is filed |
| `copy_not_sent` | The request is `filed`, and a completed copy is `failed` or `uncertain`, or the poller will not send one that has no accepted result. `unsent_copies` names the people | Each of those copies is `accepted` |
| `hosted_unavailable` | No stored fault, and the last successful check is more than 30 minutes old | A check succeeds |

## Hosted API contract

The firm stack depends on these routes. All carry the firm credential,
`x-linchpin-deployment` and `x-linchpin-user`. All answer `404 not_found` for a
request that is not this firm's and this user's, before any other check.

### `GET /v1/submissions/{id}/recipients` (extended)

Adds fields. Existing fields stay.

```json
{
  "state": "in_progress | completed | declined | expired | cancelled",
  "signing_order": "parallel | sequential",
  "recipients": [
    {"id": 41, "name": "…", "email": "…", "signing_order": 1,
     "send_status": "SENT", "status": "signed", "signed_at": "RFC 3339 or null"}
  ]
}
```

- `status` is one of the [signer states](#signer-states). The hosted service
  derives `waiting` for sequential requests.
- `state` is `expired` when any signer is `expired` and the envelope is not
  complete.
- Errors: `409 not_accepted`, `429 rate_limited`, `502 provider_error`, `503`
  as now. The firm stack treats `429` like `503`.
- The read must not download the original PDF on each call.

### `GET /v1/submissions/{id}/recipients/{rid}/link` (extended)

- `409 not_your_turn` when the signer is `waiting`.
- `409 recipient_closed` when the signer is `signed`, `declined` or `expired`.
- `409 not_in_progress` when the request is no longer in progress.
- Otherwise unchanged. The link is never stored by either side.

### `GET /v1/submissions/{id}/artifacts/{kind}` (new)

- `kind`: `signed`, `certificate`, `audit-log`.
- `200 application/pdf` with `x-sign-artifact-sha256: <hex>` over the exact body.
- `409 not_completed` unless the envelope is complete.
- At most 16 MiB per artifact; larger answers `502 provider_error`.
- Replaces `GET /v1/submissions/{id}/download`, which no firm stack calls.

### `POST /v1/submissions/{id}` (unchanged route)

The firm stack now sends `x-linchpin-owner` and `x-linchpin-actor` on every
send. The hosted service already validates and records them.

## Failure and recovery

| Event | Behaviour |
|---|---|
| Hosted service down during a poll | Try again at the next cycle; keep the state; show `hosted_unavailable` after 30 minutes without a successful check |
| Restart during a poll | Next poll repeats the read; ledger reservations stop repeat mail |
| Restart between artifact writes | Filing runs again; same bytes; `meta.bin` last |
| Stop after filing, before or between completed copies | The next poll sends the copies with no entry |
| Stop during the send of a completed copy | Not sent again; show `copy_not_sent` |
| Artifact hash mismatch | Do not file; retry at the next poll; after 3 failed attempts show `filing_failed` |
| Other filing failure (artifact read or record write) | The same as a hash mismatch |
| Hosted recipient list differs from the snapshot | Send nothing; file nothing from this check; write a log line; show `recipients_mismatch`; refuse a manual invitation resend (`409 recipients_mismatch`) |
| Mail server refuses | `failed`; poller retries an invitation up to 3 times |
| Mail deadline passes | `uncertain`; staff decide |
| Signer declines or link expires | Close; owner notice; no more invitations |
| Owner deactivated | Lifecycle continues; staff with a live link can still read and file |
| Draft key missing or wrong | Store refuses to start, as now |

## Security and privacy

- Provider credentials stay in the hosted service.
- The hosted service never calls a firm.
- No link, PDF, message body or token in logs, the ledger, `sessionStorage` or
  the service-worker cache.
- Artifact downloads are `no-store` and need `sign.record.read`.
- The poller sends only to addresses in the Send snapshot.
- Synthetic data only in tests and qualification.

## Known gaps

These items were approved and are not built (checked on 2026-12-26):

- The sender who is not the owner does not get the owner notice. This case needs
  a send for a colleague, which is deferred.
- The poller does not back off after a hosted failure.
- The draft record of a filed request is not removed.
- The filed record has no destination and no artifact size. It has no
  completion time, because the hosted service does not report one.

## Testing

Through the highest available seam, with relational assertions (rule 28):

- **Store:** the sweep keeps `outcome_unknown`, `in_progress` and `completed`
  requests past 30 days, and removes an old unsent draft. An old record's
  `invitations` array reads as ledger entries.
- **Poller (stub hosted service, fake mail):**
  - sequential, three signers: each invitation is sent only after the earlier
    signer is `signed`, and once only across a restart;
  - `not_your_turn` is not counted as a failure;
  - completion files three artifacts, then sends completed copies once each;
  - after a stop, only the completed copies with no entry are sent;
  - a hash mismatch files nothing;
  - a recipient mismatch sends nothing;
  - decline and expiry send one notice to the owner and no more invitations;
  - an `uncertain` entry is not sent again by the poller.
- **Mail:** completed copy over the size cap has no attachment and still goes;
  no link or body in the ledger or logs.
- **Auth:** a linked member can send and read for the owner; an unlinked member,
  a revoked link and an inactive owner are refused; `member_link_used` is written.
- **Routes (deferred with sending for a colleague):** a linked member's send carries owner and actor to the stub hosted
  service; record download is `no-store`; delete needs confirmation; an
  unlinked member gets `not_found`.
- **Hosted (private):** see the companion specification.

## Delivery qualification

The live run is in the `linchpin-ops` qualification plan. Release claims are
limited to what it proves. Minimum evidence:

1. One parallel request with two signers and one sequential request with three
   signers reach `filed`.
2. Each signer gets each message once; the provider sends zero messages.
3. A later signer's link is refused before their turn.
4. A decline and an expiry each produce one owner notice.
5. Filed artifacts match the hashes the hosted service reported.
6. Restarts of the firm stack and of the hosted service during a job cause no
   duplicate mail and no lost state.

## Delivery plan

One PR per row, in this order. Rows 3 and 4 can run in parallel.

| # | Repository | PR | Needs |
|---|---|---|---|
| 1 | linchpin-client | Sweep fix and Send snapshot (store changes 1–2) | — |
| 2 | linchpin-client | Auth policy version 4 | Operator review |
| 3 | linchpin-ops | Hosted contract: signer status, turn check, artifacts | Companion spec |
| 4 | linchpin-client | Mail ledger and new mail kinds | 1 |
| 5 | linchpin-client | Poller, sequential invitations, owner notices | 1, 3, 4 |
| 6 | linchpin-client | Filed records and record routes | 2, 5 |
| 7 | linchpin-client | Send for a colleague in routes and relay (deferred, not part of 0.1.1) | 2 |
| 8 | linchpin-client | Browser UI (front end) | 5, 6, 7 |
| 9 | linchpin-ops | Staging qualification run and evidence | 3, 5, 6 |
| 10 | linchpin-client | Feature page and Sign PWA spec update | 9 |

## Open items

- **Backup.** The guided setup's manual backup includes filed records. The
  firm backup role is not qualified. The release cannot claim durable filing
  before then.
- **Link expiry period.** Decided: the hosted service sets an explicit
  `meta.envelopeExpirationPeriod` `{unit: day, amount: 30}` on envelope create
  and update (linchpin-ops PR #10). The provider default is not relied on.
  The qualification run (Q5) records the resulting `expiresAt` and `expired`
  values.
