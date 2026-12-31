# ADR 0024: Browser Sign is the Sign path and runs the full signing lifecycle

**Status:** Accepted by the operator on 2026-12-20. Built. The Auth
policy change (decision 4) needs operator review before its implementation PR
merges. Hosted Sign qualification stays open. The
[lifecycle specification](../../specs/sign-completion-lifecycle.md#known-gaps)
lists the known gaps.

**Date:** 2026-12-20

**Amended (2026-12-26):** The guided setup's backup includes the filed records and `draft.key`, which encrypts them. Drafts stay out. This changes the backup consequence below.

**Amended (2026-12-31):** Two changes to decisions 5 to 7.

- The completion email to the owner, and to a sender who acted for the owner,
  also attaches the signing certificate and the audit log. Signers still get the
  signed PDF only: the audit log holds the other signers' email and network
  addresses. The size limit applies to the whole message.
- After it saves all three files, the firm stack sends the hosted service the
  SHA-256 of the signed PDF as read back from disk. The hosted service may then
  erase its copy (not switched on yet), and its signing record 3 days later.
  Email neither blocks nor starts the confirmation. This replaces "the provider
  copy must not be deleted" under Consequences once erasure is on; the firm's
  own backups are then the only other copy.

**Amended (2026-12-31, second):** The operator decided these points for the
first implementation. They replace the parts of decision 6 and the first
amendment of this date that differ.

- Signer and sender messages stay separate, also when both go to one mailbox.
- Signers get the signed PDF only. The sender gets the signed PDF, the signing
  certificate page and the audit log.
- There is one staff copy, to the sender. A separate owner copy is not part of
  the first implementation.
- A message over 16 MiB after encoding marks delivery incomplete, and staff must
  follow up. **Not in code:** the app leaves files out, says so in the message
  and records the copy as sent.
- **Decision 4 is deferred. It is not part of 0.1.1.** The text of decision 4
  stays below as a record. Auth has the member-link rule
  (`services/auth/src/store/admission.rs`). The app refuses a submission whose
  owner is not the signed-in user (`crates/auth-client/src/admission.rs`). So
  each person sends their own requests, and the sender is also the owner.

Builds on [ADR 0015](0015-firm-container-stack.md) decision 4 and
[ADR 0017](0017-sign-pwa-drafts-and-recovery-ids.md). Keeps
[ADR 0003](0003-shared-signing-service.md) and
[ADR 0008](0008-api-only-signing-licence-boundary.md) in force. Amends the
[Sign PWA specification](../../specs/sign-pwa.md) where this record says so.
Specification: [Sign completion lifecycle](../../specs/sign-completion-lifecycle.md).

## Context

The browser Sign workspace (`/app/sign`) prepares, saves, reviews and sends a
request. The firm stack then sends each recipient one invitation through firm
mail. Nothing happens after that:

- `mailboxes()` in `services/app/src/router/sign.rs` refuses sequential signing
  with more than one recipient (`sequential_unavailable`).
- No part of the firm stack polls for signing progress or completion.
- No completion email exists.
- The "filing destination" is only an ID and a display name in the hosted
  service configuration. Nothing stores a signed document.
- `sign.submission.send` and `sign.submission.read` are `owned_*` operations in
  Auth. Only the owner can send, even when an administrator has linked a member
  to that owner.
- The hosted signing service has a signed-PDF download route, but its recipient
  read returns only the provider's send status, not its signing status.

The feature page and the specification described browser Sign as optional and
unqualified. The operator decided on 2026-12-20 that browser Sign is the only
Sign path and must run the full lifecycle.

## Decision

1. **Browser Sign is the Sign path.** It is not an optional or secondary path.
   Release work qualifies it end to end. The desktop Sign app gets no new
   sending or lifecycle work.
2. **Several signers in order.** Sequential signing with up to 10 signers is
   supported. The firm stack sends signer N's invitation only after the hosted
   service reports signer N−1 as signed. The hosted service refuses to give a
   link to a signer whose turn has not come. Parallel signing stays as it is.
3. **The firm stack finds progress by polling.** The hosted service polls the
   provider. The firm stack polls the hosted service. The hosted service never
   calls a firm (ADR 0015 decision 4). The pinned provider API has no webhook
   routes, so polling is also the only verified option at the provider.
4. **Linked members can send for a colleague.** `sign.submission.send` and
   `sign.submission.read` change from owner-only to the same member-link rule
   that the draft operations use. The owner stays the named sender. Auth
   records the actor and the link on each use. The policy version increases.
5. **Filing means the firm stack keeps the record.** On completion, the firm
   stack downloads the signed PDF, the signing certificate and the audit log
   through the hosted service. It verifies their hashes and stores them
   encrypted in its state directory. Staff download them from `/app/sign`.
   The configured filing destination is the label of this store. Outside
   document systems are a later plugin.
6. **Completion email.** The firm stack sends each signer and the owner a
   completed copy through firm mail. The signed PDF is attached when the
   message fits the mail size limit. A sender who acted for the owner also gets
   the copy.
7. **Retention.** Filed records have no automatic expiry. Staff with access to
   the owner's records delete them. The 30-day draft sweep never touches a filed
   record.
8. **Code location.** New firm-side Sign code stays outside `ee/`, with the
   current Sign code in `services/app/`. The hosted services (the signing API and the
   licensing authority) live with their deployment in the private repository
   `lawyerlabs/linchpin-ops`. Reusable parts that suit `linchpin-libs` move there in their own
   PRs.
9. **Delivery is qualified before release.** A synthetic job with at least two
   sequential signers runs on the hosted staging stack against the pinned
   provider. The release claim is limited to what that run proves.

## Consequences

- The firm stack becomes the system of record for signed documents. It needs a
  backup before the release can claim durable filing. The firm backup role is a
  fixture-only library today (`deploy/firm/backup/README.md`). Until it is
  qualified, the provider copy must not be deleted, and the feature page must
  say that filed records are not backed up.
- A background poller acts on submissions that a member already sent. It has no
  browser session. Section "Background work" in the specification limits what
  it can do.
- The hosted contract grows: per-signer signing status, a turn check on links,
  and certificate and audit-log downloads. A private companion specification in
  `lawyerlabs/linchpin-ops` covers the provider side.
- `docs/features/document-signing.md` and the Sign PWA specification must change
  when each capability ships, not before.

## Alternatives

- **Keep browser Sign optional and qualify one recipient only.** Rejected by the
  operator. It leaves the signing job unfinished.
- **Email the completed copy and keep nothing.** Rejected. The firm would have
  no record that it controls.
- **Push to an outside document system now.** Deferred. It needs one
  integration and one qualification per system.
- **Leave the signed document in the provider.** Rejected. It makes the firm's
  record depend on hosted retention.
- **Owner approval before a linked member sends.** Deferred. It adds a state,
  notices and UI. A firm can ask for it later.
- **Put the new firm-side code in `ee/`.** Rejected. It splits one feature over
  two licences. The commercial control is the hosted service and its plan check.
