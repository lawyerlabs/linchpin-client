# Sign PWA: prepare, review, send and recover

Specification for #278 (internal)
under epic #273. Intent: [docs/intent/278-sign-pwa.md](../intent/278-sign-pwa.md).
Decisions: [ADR 0017](../adr/linchpin/0017-sign-pwa-drafts-and-recovery-ids.md) (drafts in `linchpin-app`, recovery IDs in `sessionStorage`), on top of [ADR 0014](../adr/linchpin/0014-staff-browser-access.md) and [ADR 0015](../adr/linchpin/0015-firm-container-stack.md).
State checked against `origin/linchpin-apps-dev` at `454aacc96`.

Completion, sequential progression, filing and lifecycle display after Send
are specified in [Sign completion lifecycle](sign-completion-lifecycle.md)
under [ADR 0024](../adr/linchpin/0024-browser-sign-completion-lifecycle.md)
and [ADR 0025](../adr/linchpin/0025-sequential-signing-paid-tier-gate.md).
Where the two differ, the lifecycle specification governs.
Builds on [ADR 0015](../adr/linchpin/0015-firm-container-stack.md) and depends on #323 and #325.

**Note (2026-12-31):** Sending for a colleague is deferred and is not part of
0.1.1. The app refuses a submission whose owner is not the signed-in user. User
stories that need such a send (32 for send, 34 and 35) are deferred.

## Problem statement

**Note (2026-12-26):** This states the problem before the work. The desktop Sign app is
removed ([ADR 0028](../adr/linchpin/0028-browser-only-staff-app.md)). Staff use Sign in
the browser.

Staff open `/app/sign` in the PWA and see "Sign is not available yet in the
browser". To send a document for signature they need the desktop Sign app.
Support staff cannot prepare or send for the lawyers they work for.
An unfinished request is lost if the desktop app or machine changes.

## Solution

A browser Sign workspace in the staff PWA. A member chooses a PDF and sees
its pages rendered on the device. They add recipients, the signing order and
a message, and place fields by mouse or keyboard. They save the draft in the
firm's own stack and send it after an explicit review. They see the recorded outcome
again after a refresh, a lost response or a restart. A member whom an
administrator has linked to named colleagues does the same for those
colleagues' drafts. Every record shows the owner and the person who acted.

## User stories

1. As a staff member, I want to open Sign in the PWA, so that I do not need the desktop app.
2. As a staff member, I want to choose a PDF with the browser file picker, so that I can start a request from any document on my device.
3. As a staff member, I want the PDF pages rendered in the page, so that I can see where fields go.
4. As a staff member, I want a clear refusal for an encrypted, malformed or over-limit PDF, so that I know why it cannot be used.
5. As a staff member, I want to know the PDF stays on my device until I save or send, so that client documents do not reach a server early.
6. As a staff member, I want to add recipients by name and email, so that the right people sign.
7. As a staff member, I want to set parallel or sequential signing order, so that signatures happen in the required order.
8. As a staff member, I want to write a title and message, so that recipients know what they are signing.
9. As a staff member, I want to place signature, initials and date fields by clicking on a page, so that placement is fast.
10. As a keyboard user, I want to add a field with a button and move or resize it with the arrow keys, so that I can place fields without a pointer.
11. As a screen-reader user, I want each field announced with its page, position, type and recipient, so that I know what I placed.
12. As a staff member, I want each signer to need at least one signature field before Send, so that no signer is left out.
13. As a staff member, I want to save my draft in the firm's own stack, so that it survives a refresh, a closed tab or another device and does not leave the firm before Send.
14. As a staff member, I want to reopen my saved drafts from a list, so that I can continue later.
15. As a staff member, I want to delete a draft, so that abandoned work does not linger.
16. As a staff member, I want unsent drafts to expire after 30 days, so that stale client documents are not kept.
17. As a staff member, I want a warning before I leave with unsaved changes, so that I do not lose work.
18. As a staff member, I want to see the firm's filing destination as read-only text, so that I know where signed documents go.
19. As a staff member, I want a review screen that shows the document, recipients, order, fields and destination, so that I can check before sending.
20. As a staff member, I want Send to need an explicit confirmation, so that I do not send by accident.
21. As a staff member, I want to see "accepted" after a successful send, so that I know the provider has the request.
22. As a staff member, I want a clear message when the monthly free allowance is used up, so that I know why the send was refused and that nothing was sent.
23. As a staff member, I want the page to show the recorded outcome after a lost response, so that I do not send twice.
24. As a staff member, I want an uncertain send shown as blocked after a refresh or restart, so that nobody resends before an operator reconciles it.
25. As a staff member, I want a clear "unavailable" state when Signing or Auth is down, so that I do not think a send happened.
26. As a staff member, I want the stored PDF removed after a successful send, so that the firm stack keeps only what it needs.
27. As an administrator, I want to grant a member permission to act for named colleagues, so that a clerk can work for their lawyers.
28. As an administrator, I want to revoke that grant, so that access ends when duties change.
29. As an administrator, I want grants to be explicit even for me, so that nobody acts for others by default.
30. As a granted member, I want to see the drafts of the colleagues I act for, so that I can prepare their requests.
31. As a granted member, I want to create a draft owned by a named colleague, so that the lawyer remains the owner.
32. As a granted member, I want to edit, delete and send those drafts, so that I can finish the work.
33. As a granted member, I want to be refused for any colleague I am not linked to, so that access stays narrow.
34. As an owner, I want to see who acted on my draft, so that I know who sent on my behalf.
35. As an owner, I want to read the outcome of a send someone made for me, so that I can follow up.
36. As a recipient, I want the request to name the owning lawyer, so that I know whose document it is.
37. As a firm, we want direct calls that bypass the page to follow the same rules, so that the browser is not the only control.
38. As a firm, we want delegated tokens never to reach the browser, so that a page compromise cannot reuse them.
39. As a firm, we want no PDF, draft or reply in browser storage or the service-worker cache, so that a shared device keeps no client data.
40. As an operator, we want every draft action and send recorded with owner and actor, so that we can audit what happened.
41. As a staff member, I want to see each signer's progress after Send — signed, waiting for their turn, pending, declined or expired — so that I know where a request stands.
42. As a staff member, I want a sequential request to invite each signer only after the previous signer has signed, so that signatures happen in the required order.
43. As a firm on the free tier, I want a sequential request with more than one signer to be refused at Send with a clear reason, so that the paid-plan boundary is visible before anything goes out.
44. As a staff member, I want each signer and the owner to receive a completed copy when signing finishes, so that everyone has the signed document.
45. As a staff member, I want the signed PDF, signing certificate and audit log kept on the firm's server, so that the firm holds the record.
46. As a staff member, I want to download a filed record and delete one I no longer need, so that records stay under the firm's control.
47. As an owner, I want to be told when a request is declined or expires, so that I can follow up.

## Implementation decisions

### Rendering

- The sign module renders with `craft-pdf` raster compiled to
  `wasm32-unknown-unknown`, at the workspace's pinned craft-libs revision.
  Feasibility evidence: a disposable probe on `454aacc96` built in release,
  rendered a synthetic three-page PDF in headless Chrome (1224×1584 px at
  scale 2, about 10 ms after a 15 ms module start), and returned a clean
  open error for a malformed file. The module is 5.97 MB raw and 2.13 MB
  gzip, compared with 1.49 MB and 0.40 MB for the Share module.
- Rendering runs off the page's main thread or in short steps, with a
  bounded cache of rendered pages, so a large document does not freeze the
  page. The module applies the same input and output limits as native Sign
  preview and maps backend panics to a truthful error.
- A fallback renderer is chosen only if `craft-pdf` fails a real document
  in testing. No upstream craft-libs change is made for this work.

### Placement

- Rendered pages are canvas images. Fields are DOM elements in an overlay,
  so they are focusable and in the accessibility tree.
- Coordinates and sizes are percentages of the page, matching Signing's
  canonical package shape: one-based page, values from 0 to 100, rounded to
  the canonical precision Signing accepts.

### Where each part runs (ADR 0015)

- **Browser:** rendering, placement, review. Holds the PDF in page memory.
- **`linchpin-app` (firm stack):** Sign API for the page, Auth admission
  checks, the draft store, the relay to the Linchpin API, and all Sign
  email through the firm's mail server (ADR 0017 §3). Under ADR 0015
  §4 `linchpin-app` makes the `linchpin:sign:staff` admission check in place of
  the product.
- **Linchpin API:** the multi-tenant signing service from #325.
  It checks the firm credential (#323), applies the per-firm allowance,
  keeps the request-ID journal and uncertain-send block, and calls
  Documenso. It never stores drafts.

### Staff Sign operations

All are checked by `linchpin-app` against the firm's Auth, per phase, with the
draft or submission owner as the target's `auth_user_id`.

| Operation | Kind | Target | Purpose |
|---|---|---|---|
| `sign.draft.create` | mutation | `sign_draft` with owner | Create a draft owned by self or a linked colleague |
| `sign.draft.save` | mutation | `sign_draft` with owner | Replace the PDF and package of an unsent draft |
| `sign.draft.read` | read | `sign_draft` with owner | Reopen a draft with its package digest, destination and `send_block` |
| `sign.draft.list` | read | `sign_installation` | List drafts the caller owns or acts for |
| `sign.draft.delete` | mutation | `sign_draft` with owner | Delete an unsent draft |
| `sign.submission.send` | mutation | `sign_submission` with owner | Send from a draft through the Linchpin API |
| `sign.submission.read` | read | `sign_submission` with owner | Read the recorded outcome; the sender, who is also the owner |

### Draft store (firm-side)

- `linchpin-app` stores drafts in its state directory in the firm stack. No
  draft or PDF is sent to Linchpin before Send. This is a deliberate
  exception to `linchpin-app` holding no product data; ADR 0017
  records it.
- Drafts are encrypted at rest with a key file that `linchpin-app` creates
  once with mode 0600, as it does for the firm credential. Saves are atomic.
- Unsent drafts expire 30 days after their last save. Delete, expiry and an
  accepted Send remove the PDF; nothing recovers it.
- Each draft records its owner and the last actor. Limits: 10 MiB PDF,
  16 MiB JSON, the canonical package rules Signing already enforces.
- One owner's live drafts can use 500 MiB. At that size a new draft is
  refused, but a stored draft can still be saved.

### Send and recovery

- On Send, `linchpin-app` checks `sign.submission.send` for the owner, then
  relays the snapshot-bound native request to the Linchpin API with the firm
  credential, the owner's and the actor's Auth user IDs, and the request ID.
- The Linchpin API records owner and actor in its journal and distributes
  with `distributionMethod: "NONE"` and every Documenso email flag off. The
  accepted reply to `linchpin-app` carries each recipient's signing link. The
  allowance,
  allowance-before-dispatch, uncertain-send block and replay by request ID
  work as today, per firm (#325).
- Recovery reads the outcome by request ID through `linchpin-app`, after a
  `sign.submission.read` check for the owner. The Linchpin API trusts the
  firm stack for the user decision (ADR 0015 §4), so Auth decides read access
  through `linchpin-app`. The app also requires the reader to be the owner.
- An accepted send deletes the draft PDF. An uncertain send keeps the draft
  blocked, and the page shows it as blocked.

### Sign email (firm mail server)

- Config `mail_file`: the one firm mail setting, with the form of Auth's
  `email_delivery` (SMTP, executable or `"disabled"`). The earlier `sign.mail`
  still works without `mail_file`. Without mail, `/app/sign` offers no Send.
- A change of mail server in the browser sends a code through the new server
  ([ADR 0023 amendment](../adr/linchpin/0023-single-admin-console.md#amendment-one-mail-setting-for-each-firm-2026-12-26)).
- Messages: invitation, next-signer invitation, completed copy with the signed
  PDF attached, and owner notices to the owner for rejection, expiry and
  cancellation. There are no reminders. `Reply-To` is the owner's address from Auth. The
  subject and text name the firm and the owner. Templates are English, in
  the translation system.
- The outbox in the state directory keeps one record per message: request
  ID, recipient ID, kind, time, attempts, result and the mail server's
  message ID. It keeps no link and no message body.
- After an accepted dispatch, `linchpin-app` queues the invitations from the
  reply, sends them and records each result. It retries a refused invitation
  after 5, 15 and 60 minutes and shows "Email not sent" with a "Send again" action.
- `linchpin-app` polls the Linchpin API for open requests (default every
  90 to 150 seconds, with no backoff on failure). When a sequential signer finishes,
  it asks for the next signer's link and sends it. When the request
  completes, it downloads the signed PDF, signing certificate and audit log
  through the Linchpin API, verifies their hashes and stores them encrypted
  in the firm state directory as a filed record, then sends the completed
  copies. It deduplicates by mail ledger record, so a restart does not
  resend a delivered message.
- A link is fetched from the Linchpin API when a message is built and is
  dropped after. No link reaches the browser, a log or the outbox.
- The Linchpin API adds: read a recipient's link for a request (refusing
  out-of-turn, closed and no-longer-in-progress signers), read signing
  status per recipient, and download the completed artifacts. Each checks
  the firm credential and the firm's own request. See
  [Sign completion lifecycle](sign-completion-lifecycle.md).

### Destination

- The Linchpin API holds each firm's one filing destination. `linchpin-app`
  reads its ID and display name from the Linchpin API and includes them in
  the draft read reply. The page shows them read-only and returns them
  unchanged; the Linchpin API refuses a mismatch.
- The destination is the label of the firm-stack filed-record store
  (ADR 0024 decision 5). On completion the firm stack keeps the signed PDF,
  certificate and audit log itself; outside document systems are a later
  plugin. Filed records have no automatic expiry and are never touched by
  the 30-day draft sweep.

### Auth grants

- Auth stores member-to-member links: "member A may act for member B". Only
  an administrator can create or revoke a link, through the administrator
  page. Administrators get no implicit link.
- For staff Sign operations whose target carries an owner, Auth allows the
  call when the caller is the owner, or holds a live link to the owner and
  both members are active. Otherwise it denies with `not_permitted`.
  The Auth rule includes `sign.submission.send` and `sign.submission.read`
  (ADR 0024 decision 4, policy version 4). The app does not use a link for
  these two: sending for a colleague is deferred.
- Creating, revoking and using a link writes Auth audit events. A decision
  made through a link reports both the caller and the owner.
- This changes policy for `linchpin:sign:staff`, so the policy version
  increases and the staff operations contract is updated.

### linchpin-app Sign API

- `/app/sign/api/…` serves the draft and submission operations above.
  Same-origin and CSRF checks, `no-store`, no logging of bodies or tokens,
  and a browser-supplied `Authorization` header is never used.
- The relay to the Linchpin API uses `.proxy(None)`, no redirects, bounded
  bodies, and separates "not sent" from "outcome unknown", as the Share
  proxy does.

### Browser state

- The PDF and the draft live in page memory and in Signing only.
- Before the first send `POST`, the page writes only the 32-hex request ID
  and the draft ID to `sessionStorage`, and clears them after a final
  outcome is displayed.
- The service worker caches none of the Sign routes or replies.
- `document.body.dataset.busy` is set during a save or send, so the shell
  does not apply an update mid-request.

## Testing decisions

- Tests check behaviour through the highest seam available: Signing's HTTP
  handler with a stub provider and a stub Auth, linchpin-app's router with fake
  forwarders, and the sign module's flow logic as plain Rust.
- **linchpin-app drafts:** create, save, read, list, delete and expiry; owner
  and actor recorded; encrypted at rest; persists across restart; no call to
  the Linchpin API before Send. Prior art: `services/app/tests/it`.
- **Send relay:** with a stub Linchpin API — full send; PDF removed after an
  accepted send; the eleventh free send refused before dispatch; lost-response
  recovery makes no second dispatch; an uncertain send stays blocked after a
  restart; unlinked member refused. A linked member's send is deferred.
- **Linchpin API:** owner and actor stored and returned; direct calls with a
  valid firm credential follow the same rules. Prior art: `staff_test.go`,
  `submissions_test.go`, `native_client_test.go`, and #325's tests.
- **Auth:** link create and revoke by an administrator only; allow for owner
  and linked member; deny for an unlinked member, a revoked link and an
  inactive owner; audit events written. Prior art: the admission tests in
  `services/auth`.
- **linchpin-app API:** route mapping, wrong origin refused, oversize body
  refused, browser-supplied tokens never used, `no-store` on every reply,
  Auth denial makes no store or relay call. Prior art: the Share proxy tests.
- **Sign module:** placement maths stays inside the page and round-trips to
  canonical percentages; keyboard moves and resizes; review blocks Send when
  a signer has no signature field; status mapping for accepted,
  allowance refused, blocked and unavailable. Prior art: the Share module
  flow tests.
- **Sign email:** with a fake mail executable — invitations sent after an
  accepted dispatch; a mail failure keeps the request accepted and shows
  "Email not sent"; "Send again" sends once more and dispatches nothing;
  sequential next-signer mail sent once across a restart; completed copy
  carries the PDF; no link in logs, outbox or browser replies; Sign refused
  when mail is not configured. Linchpin API: `NONE` distribution with every
  email flag off, against a stub provider. Manual check on the test
  Documenso: zero Documenso emails through to `COMPLETED`.
- **Lifecycle:** with a stub hosted service — sequential invitations follow
  earlier signatures exactly once; an out-of-turn answer is not a failure;
  completion files the artifacts and sends each completed copy once; an
  artifact hash mismatch files nothing; a decline closes the request and
  sends one owner notice; the status reply carries the lifecycle object;
  completed-copy and owner-notice resends require confirmation for a
  duplicate. Prior art: `sign_poller` and `router::sign` tests in
  `services/app`.
- **Accessibility:** a keyboard-only pass and a screen-reader pass of the
  full journey, recorded in the PR.
- Assertions check relations and counts (dispatch count, inside the page,
  changed), not exact values we chose.

## Out of scope

PDFCraft. Server-side rendering. pdf.js or PDFium unless `craft-pdf` fails a
real document. More than one filing destination, or filing into an outside
document system. Firm-wide grants. Reconciliation accounting (#79).
Changes to the desktop Sign app. Multi-tenancy and the firm credential check
themselves (#325, #323). Drafts and the outbox in the firm backup (operator
decision, 2026-12-15). Automatic reminders (staff send reminders by hand in
the first release). Mail through the Linchpin relay. Staging qualification
and release claims — see the lifecycle specification; nothing here claims
live delivery until that run proves it.

## Further notes

- The service worker caches only the offline page and stylesheet, so the
  browser's HTTP cache, not the service worker, holds the 2.13 MB gzip module
  between visits. Serve it with a versioned path and long cache headers, and
  check the first-load time on the firm network.
- The renderer licences are already in `docs/dependencies/sign-preview.md`;
  the browser build adds `wasm-bindgen` glue, as Share already does.
