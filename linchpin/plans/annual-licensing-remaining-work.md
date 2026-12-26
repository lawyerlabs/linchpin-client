# Annual licensing: proposed remaining issues

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

The existing #245 tracks the original Plan & usage delivery. Its children
#246–#250 are closed and do not cover the subsequently agreed CAD $100 annual
bundle and ten-active-staff policy. These are proposed issue scopes, not
published issues or evidence of completed work.

1. **Qualify the local licensing authority import (remaining: freeze notice
   in `lawyerlabs/shared`).** Provenance verified byte-identical (30 of 30
   files); unit, vet and temporary-Postgres integration tests passed; the
   repeatable local rehearsal (the authority's `scripts/qualify-local.sh`)
   passed startup, restart, backup/restore and idempotent activation retry.
   Source of truth, no two-way sync and licence disposition are recorded in
   the authority's `IMPORTS.md` (outside this repository). Remaining: add the
   freeze notice in
   `lawyerlabs/shared` for `layer-licence/` frozen at
   `9f08570dd81e2a9f9b26d55e33935c9af82f53da`.
2. **Issue and renew the Sign/Share bundle.** Extend the imported authority to
   issue installation-bound LP2 receipts for both capabilities. Activate the
   first year on redemption, extend early renewals from the existing expiry,
   preserve binding and monotonic revision, and make lost responses and
   concurrent retries idempotent. Confirm the proposed UTC calendar anniversary
   and leap-day rule before encoding it. Exercise synthetic keys and temporary
   storage. Preserve legacy grants and endpoints.
3. **Integrate Admin activation and status.** Use authorized service-owned
   operations and show partial activation, expiry, retry and unavailable
   states truthfully. Preserve service authorization and independent counters.
   Keep the ten-active-staff limit in Auth and test concurrent membership
   updates, denied users and over-limit legacy firms.
4. **Synthetic cross-component acceptance.** Rehearse activation, Sign and
   Share usage, expiry, offline operation, early and late renewal, lost
   responses, restart, same-installation restore, clone refusal and wrong-firm
   or revoked access. Verify logs and audit output exclude credentials and
   content. Document platform and human accessibility evidence separately.
5. **Purchase fulfillment and release qualification.** Design verified CAD
   $100 purchase fulfillment and durable event deduplication using the existing
   billing boundary, plus tax, refunds, transfer and customer notice. This is
   future scoped work: real payment processing, provider calls, deployment and
   live credentials are not authorized by the current handoff.
   Design: [annual purchase fulfillment](../contracts/firm-apps/workflows/annual-purchase-fulfillment-proposed.md).

PR #301 contains the annual contract proposal, Auth limit, LP2 verifiers and
local authority import; it must not be treated as completing these issues.
