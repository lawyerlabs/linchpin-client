# ADR 0025: Sequential signing is a paid-tier feature, gated at Send

**Status:** Accepted by the operator on 2026-12-20.

**Plan source amendment:** Accepted by the operator on 2026-12-25. The licensing authority's receipt replaces the Sign plan read. See the amendment at the end of this record.

**Date:** 2026-12-20

Amends [ADR 0024](0024-browser-sign-completion-lifecycle.md) decision 2, which
makes sequential signing with up to 10 signers part of the Browser Sign
lifecycle. Keeps [ADR 0024](0024-browser-sign-completion-lifecycle.md)
decision 8 in force: new firm-side Sign code stays outside `ee/`. Takes
precedence over [ADR 0019](0019-per-module-entitlements.md) decision 6 for
this one gate only; ADR 0019 remains Proposed and does not govern this
decision. This record is technical only: pricing, trials and grandfathering
are product decisions recorded elsewhere, if at all.

## Context

ADR 0024 decision 2 supports sequential signing, and the implementation
merged in PR #128 sends only the first signer's invitation at Send and
invites each later signer from the background poller. Nothing in that
implementation decides who may use sequential signing. The only plan data
the firm stack has is `PlanSnapshot` in `crates/auth-client/src/plan.rs`,
which carries a `PlanKind` (Free, Active, Expired, Unavailable) and no
feature flags. There is one paid tier: a Sign plan in `Active` state.

The background poller has no browser session. It reads only the encrypted
Send snapshot and acts on submissions that a member already sent. Any
entitlement check that needs a session can therefore run only at Send.
The operator decided on 2026-12-20 that sequential signing is a paid-tier
differentiator: parallel signing stays available to every firm, and
sequential signing with more than one recipient is available only on the
paid tier.

## Decision

1. **Entitled means the Sign plan is `Active`.** A sequential package with
   more than one recipient may be sent only when a plan read for the Sign
   product returns a `PlanSnapshot` with `PlanKind::Active`. Single-recipient
   and parallel packages are never gated. There is no feature flag to add:
   with one paid tier, `Active` is the entitlement.
2. **The gate runs at Send only.** `send` in `services/app/src/router/sign.rs`
   checks entitlement before `mailboxes()` and before any reservation or
   invitation. The poller is unchanged: it has no session, so it cannot
   check, and it must not refuse work already sent.
3. **Fail closed.** If no plan is configured, or the plan read fails, or
   the plan is Free, Expired or Unavailable, a sequential multi-recipient
   Send is refused with `422 sequential_unavailable`. The firm must not
   send sequential work it cannot prove is entitled.
4. **In-flight requests finish.** If entitlement lapses after Send, the
   poller continues to invite the next signer and file the record. The
   gate applies to new Sends only; it never cancels or blocks a request
   already in flight.
5. **The gate stays outside `ee/`.** The check lives in `services/app/`
   next to the rest of the Sign send path, per ADR 0024 decision 8. It
   does not move sequential signing into `ee/`, and it does not wait for
   ADR 0019's per-module receipts.

## Consequences

- A firm on the free tier that prepares a sequential package sees a plain
  `sequential_unavailable` refusal at Send and can switch to parallel
  signing. No partial send happens: the check runs before the first
  invitation.
- The plan read happens on every sequential Send. A plan-service outage
  refuses sequential Sends (fail closed) while parallel Sends are
  unaffected.
- If a second paid tier is added later, or `PlanSnapshot` gains feature
  flags, this decision must be revisited: `Active` alone will no longer
  distinguish tiers. Until then, adding a flag would be speculative.
- The browser UI (PR 8) must show the refusal truthfully as "not included
  in your plan", not as an error. That wording is UI work, not decided
  here.

## Alternatives

- **Gate in the poller as well.** Rejected. The poller has no session and
  reads only the encrypted Send snapshot; a session-based plan read is
  impossible there. Blocking in-flight requests on a lapsed plan would
  strand signed documents.
- **Degrade gracefully when the plan read fails.** Rejected. Sending
  sequential work without proof of entitlement defeats the paid-tier
  boundary. Parallel signing is unaffected, so the failure mode is
  narrow.
- **Move sequential signing to `ee/`.** Rejected, per ADR 0024 decision
  8. It splits one feature over two licences and puts the gate behind a
  boundary the poller cannot cross.
- **Wait for per-module receipts (ADR 0019).** Rejected. ADR 0019 is
  Proposed, changes the plan format shipped clients read, and is not
  needed to distinguish one paid tier from the free tier.
- **Refuse all multi-recipient sequential work.** Rejected. It was the
  pre-ADR-0024 behaviour (`sequential_unavailable` in `mailboxes()`), and
  ADR 0024 decision 2 replaced it with supported sequential signing.

## Amendment 2026-12-25 (accepted by the operator)

The plan for this gate comes from one source: the licensing authority's
bundle receipt (`POST /v1/bundle/receipt`, deployment + licence credential in
the body). Only hosted Sign serves the send route, and hosted Sign requires
`licence`, so the Sign `PlanExchange` read is removed from the gate. Without a
licence authority the gate refuses. `POST /v1/firm/check` was considered first
but needs a bearer app key for registered services, which a firm app must not
have, so it is not used.

Only an LP2 receipt with a future `expires_at` entitles sequential sending. A
rate-limited or unavailable authority answers `503 plan_check_unavailable`, so
the person can try again. Every other refusal stays
`422 sequential_unavailable`. All other decisions in this ADR are unchanged.

For hosted Sign the admin plan page shows the plan and expiry of the receipt
from the current licence action. An ordinary load tells the administrator to
select Check for licence. It shows no Sign usage figures and no Sign receipt
form. Share results are unchanged.
