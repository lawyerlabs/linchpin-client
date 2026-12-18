# Proposed annual Sign and Share plan contract

[ADR 0016](../../../../docs/adr/linchpin-dev/0016-annual-licensing.md) governs current licensing. Its authority, credential binding and firm-mode verification decisions take precedence over earlier assumptions in this proposal.

This is an implementation proposal for #245. The commercial and seat decisions
below were made by the operator on 2026-12-14. This proposal does not establish production issuance or purchase integration,
and does not authorize real payment
processing, credentials, email delivery or deployment.

## Agreed terms

- CAD $100 buys one year of Sign and Share for one deployment, starting on
  activation. Renewal is manual. An early renewal adds a year after the
  existing expiry; without renewal, the deployment returns to Free.
- Both plans permit at most ten active firm staff, including administrators,
  shared across Sign and Share. Creation or reactivation of another active
  staff member is refused at the limit. Existing accounts above the limit are
  not disabled. Authentication and existing administration remain available.
- Paid removes the separate Free caps of five accepted Sign sends and five
  successful Share creations per deployment per UTC month. It does not remove
  authorization, rate limits, storage safeguards or provider restrictions.
- The paid entitlement works offline until its paid expiry. Existing content,
  recipient access and signing completion remain available after expiry.
  The existing Sign uncertain-send block remains independent of plan state.

Proposed calculation: treat a year as a calendar year on the UTC activation or current expiry date;
if the next year lacks that date, use its last day of that month. On renewal
after expiry, begin the new year at activation. A repeated activation or
payment event must not extend the term twice.

## Receipt proposal

Keep the existing `LP1` verifier and its seven-day lifetime unchanged. Add a
versioned `LP2.<key-id>.<base64url-payload>.<base64url-signature>` receipt,
signed by the existing first-party authority using a dedicated Ed25519 key.
The signature covers the exact ASCII bytes before the final dot. The bounded,
strict JSON payload has the same binding and revision fields as `LP1`:
`installation_id`, `revision`, `issued_at`, `expires_at`, and `features`.
For this bundle the features are exactly `sign.unlimited_sends` and
`share.unlimited_creations`; reject unknown or duplicate fields and features,
unknown versions or keys, wrong deployment bindings, invalid signatures,
nonpositive or future issue times, invalid expiry, and rollback in revision.

An `LP2` receipt is valid only under a key ID starting with `lp2-`; an `LP1`
receipt is invalid under such a key. An `LP1` signing key therefore cannot mint
a paid annual receipt.

The authority computes `expires_at` from the verified purchase and renewal
history. `LP2` must carry a finite expiry. The period between `issued_at` and
`expires_at` must not exceed `5 * 366 * 86400` seconds (158 112 000 s, roughly
five years). An early renewal can extend an already-paid term, so a one-year
maximum is too tight; five years bounds mistaken or leaked-key issuance.
Issuance is restricted to the authority's checked, idempotent purchase and
activation workflow. It must never trust a caller's claimed price, term or paid
status. A receipt from a clone's new deployment ID
is rejected; a verified same-installation restore preserves the old binding
and accounting. Clones and unverifiable restores require operator reconciliation.

Share and single-firm Sign verify and store the grant independently.
Firm-mode Sign uses the authority check in ADR 0015. A valid local bundle
removes only their respective Free cap; an authentic expired grant falls back
to Free. Missing or corrupt state, a known clock rollback or an unverifiable
grant conveys no Paid entitlement. Independent admission, service and state
safety checks still apply. Monthly
accounting continues during Paid and is never reset by activation or renewal.

## Authority, seats and Admin

The authority is the hosted licensing authority. The frozen `shared/layer-licence`
activation codes and one-hour check receipts are separate from annual bundles.
The annual purchase and activation flow produces one `LP2` grant for both apps.
Keep issuer keys server-side. The firm's administrator may need an online
connection to activate or renew; after the receipt is installed, operation is
offline through `expires_at`. A grant cannot be remotely revoked immediately
while the deployment remains offline.

Auth owns the active-staff count and performs the limit check in the same
serialized membership transaction as creation or reactivation. The check
applies equally to both plans and does not call the licence service. Disabling
a staff member frees a place; existing users and the last active administrator
are protected by the existing Auth invariants. Direct API and browser callers
receive the same decision.

Admin presents authorized activation and status; it owns neither a seat count
nor usage ledger. It applies the same receipt through each service's existing
protected activation boundary. These independent writes are not atomic: show
partial activation accurately and allow an explicit idempotent retry. Never
claim both products are paid because only one accepted the receipt.

Use the existing shared billing package and its accepted central webhook
ingress for a future purchase-to-licence path. Product-specific fulfillment
must validate a verified CAD $100 bundle purchase and durably deduplicate its
event before it changes a grant. Secure the internal event handoff and preserve
idempotence across crashes and retries. Refund, tax, customer notice and
transfer workflows need separate explicit product decisions before release.

## Required local evidence

Use synthetic keys, users, purchase events and temporary storage. Prove both
verifiers accept the same valid bundle and reject altered, wrong-installation,
wrong-feature and older-revision receipts; old `LP1` behavior remains intact.
Exercise activation, partial failure and retry, paid expiry, early and late
renewal, leap-day anniversaries, offline operation, clock rollback, restart,
same-installation restore and clone refusal. Exercise the tenth and eleventh
staff member, concurrent additions, reactivation, an existing over-limit firm,
administrator recovery and direct API denial. Verify billing event replay and
crash recovery with stubs. Never log credentials, purchase secrets, document
contents or recipient links.
