# ADR 0016: Annual Sign and Share licensing

**Status:** Accepted by the operator on 2026-12-15. It records terms the
operator decided on 2026-12-14 and 2026-12-15 and the design merged for
#301–#306 and #311; Decision 7 is implemented in #321. It authorizes no live
payment, credentials, email, issuance or deployment.
[ADR 0029](0029-licence-sales.md) amends decisions 1 and 5 for sales.

**Issues:** Tracker #245 (internal);
#311 (internal) (receipt fetch).
Builds on [ADR 0013](0013-auth-service-admission.md) and
[ADR 0014](0014-staff-browser-access.md). Enrolment follows
[ADR 0015](0015-firm-container-stack.md). Detail lives in the
[annual plan contract](../../../linchpin/contracts/firm-apps/workflows/annual-plan-proposed.md),
the [fulfillment contract](../../../linchpin/contracts/firm-apps/workflows/annual-purchase-fulfillment-proposed.md)
and the licensing authority reference (hosted, not part of this repository).
See the [ADR index](INDEX.md) for how these decisions fit together.

## Context

The licensing approach was recorded only in proposed contracts. One line of
the plan contract ("extend `shared/layer-licence`") no longer matches the
code. A review of #311 against ADRs 0013 and 0014 found that the staff PWA
called the authority after only a session check, so any active staff member
could spend a code or bind the deployment credential.

## Free Share amendment

The owner-confirmed [free offer](https://github.com/lawyerlabs/linchpin-ops/issues/269)
supersedes the Share publication cap in decisions 1 and 8. A provisioned Free
deployment can publish files and notes without a monthly cap or paid receipt.
Expiry of a Share grant returns to the same free publication policy. Share
continues counting successful publications and enforcing operational limits.
A current LM1 Share grant with an explicit monthly limit still applies its
signed limit.

## Free Sign amendment (2026-12-31)

The single-firm Sign limit in decision 1 is superseded. Free Sign now gives
ten accepted Sign sends each UTC calendar month, in single-firm mode and in hosted firm mode. A Paid plan has no monthly limit.

## Decision

1. **Terms.** CAD $100 buys one year of Sign and Share for one deployment.
   The term starts at activation. Renewal is manual. Free and Paid both allow
   at most ten active staff. In hosted firm mode, a connected Free firm gets
   ten accepted Sign sends per UTC calendar month. Single-firm Sign allows
   five accepted sends per deployment per UTC month. The Share terms recorded
   by this decision were five successful creations per deployment per UTC
   month. Paid removes only the caps.
2. **Term arithmetic.** Paid-through is the anchor UTC day plus N years.
   Feb 29 becomes Feb 28 in a year without it. `expires_at` is 00:00Z of the
   day after paid-through. An early renewal makes N+1 on the same anchor. A
   late renewal resets the anchor to today with N=1. A repeated activation
   or payment never extends twice.
3. **Authority.** The hosted licensing authority is the one licensing authority.
   `lawyerlabs/shared` `layer-licence/` is frozen at `9f08570dd`; this
   supersedes "extend `shared/layer-licence`" in the plan contract. Signing
   keys stay on the authority.
4. **Receipt.** One `LP2` receipt grants both products for one deployment.
   It is valid only under a key ID that starts with `lp2-`, carries a finite
   expiry, and spans at most `5 * 366 * 86400` seconds. Issuance happens only
   in the authority's checked, idempotent activation and mint paths. It never
   trusts a caller's price, term or paid status.
5. **Codes.** Every verified purchase mints one code, derived as
   HMAC-SHA-256 of `"linchpin-bundle-v1\0" + purchase_ref`. Only its digest
   is stored. A failed auto-redeem still returns the code, so a payment never
   disappears.
6. **Delivery.** The staff PWA (`services/staff-web`) holds one fetch
   credential per deployment on the server. It never reaches a browser.
   Enrolment at setup binds the credential digest to the deployment with
   Free status ([ADR 0015](0015-firm-container-stack.md)). A purchase or
   code then attaches a grant to that enrolment; a different digest is
   refused and the code stays unused; a redemption without a digest binds
   the enrolled one. The enrolled credential is staff-web's
   `licence.credential_file`, so one credential serves receipts, the firm
   check and mail. Operators recover with `bundle bind`, which replaces the
   digest on the grant and the enrolment together. A deployment that is not
   enrolled keeps the #311 rule: the first digest sent binds the grant.
   `POST /v1/bundle/receipt` returns one 403 for every unauthenticated case,
   409 only after the credential matches, and never issues or writes. The
   native Admin does not fetch.
7. **Authorization.** Before staff-web calls the authority, Auth must admit
   the session for `sign.plan.activate` and `share.plan.activate` (ADR 0013).
   Auth policy allows only firm administrators. A refusal never reaches the
   authority.
8. **Verification.** Share and single-firm Sign each verify and store the
   receipt locally and remove only their own Free cap. In firm mode, Sign
   uses the licensing authority's plan on each firm check and stores no
   receipt, as specified by ADR 0015 decision 4. Local receipt writes are
   independent. The UI names a partial result and allows an idempotent retry. A valid
   receipt works offline until expiry, then the product falls back to Free.
   Missing, corrupt or unverifiable state, or a known clock rollback, stays
   Free for new operations.
9. **Staff limit.** Auth owns the active-staff count and checks it in the
   same transaction as creation or reactivation. It never calls the
   licensing authority.

## Consequences

- A grant cannot be revoked while a deployment is offline; it lapses at
  `expires_at`. The five-year ceiling bounds a leaked key or mistaken issue.
- Enrolment (`POST /v1/firm/enrol`) is built in the authority. Nothing in
  staff-web calls it; the setup app (ADR 0015 §8) must enrol staff-web's
  licence credential before the first purchase.
- A clone gets a new deployment ID and no grant. A verified restore or
  `bundle move` keeps the binding.
- staff-web's `licence` config requires `plan.admission` with each
  product's installation ID.
- The fulfillment contract §12 records the later owner decisions on refunds,
  tax scope, manual delivery, and key custody, along with the outstanding
  live checkout and fulfillment decisions.
