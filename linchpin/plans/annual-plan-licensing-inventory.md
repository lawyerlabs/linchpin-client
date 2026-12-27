# Annual Sign and Share plan: implementation inventory

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Working proposal for #245. This records the owner's 2026-12-14 direction;
it does not change the currently enforced receipt or seat policy.

## Owner direction

- CAD $100 per year covers Sign and Share for one deployment.
- Up to ten active firm staff share that allowance across the two apps;
  administrators count. Paid use has no fixed send or share cap, while
  existing safety and abuse controls remain in force.
- The first paid year starts when the firm activates its purchase. The firm
  renews manually each year, and an early renewal adds a year after the current
  expiry. Without renewal, the deployment returns to Free; existing content
  and signing completion remain accessible.
- A signed licence works offline through the remainder of the paid year.
  An administrator cannot add or reactivate an eleventh active staff member;
  existing users and administration remain accessible. The ten-staff limit
  also applies to Free. Existing approved installation, restore and Auth
  boundaries continue until explicitly changed.

## Existing components

- The hosted signing adapter's entitlement package and
  `services/share/src/entitlement.rs` independently verify the same
  installation-bound `LP1` Ed25519 receipt.
  Both reject a validity interval greater than seven days. Each service owns
  activation, allowance decisions and durable accounting; Admin presents them.
- `~/sites/shared/layer-licence` at `9f08570dd` is the existing first-party
  licensing authority. It accepts signed billing events, stores installation-
  and workspace-bound module grants, and redeems single-use activation codes.
  A paid code covers one module and adds a bounded number of days. `/v1/check`
  issues a different receipt format valid for at most one hour. It does not
  currently issue an `LP1` Sign-and-Share bundle or enforce the ten-staff rule.
- `~/sites/shared/packages/billing` supplies product-neutral Checkout,
  verified webhook handling and idempotent event processing. Its accepted
  ADR routes public Stripe webhooks through `wh-listener`; product-specific
  order fulfillment and entitlement policy remain the product's responsibility.
  This inventory does not establish a running deployment or live configuration.

## Proposed delivery boundaries

1. Finalize the remaining seat and installation recovery contracts. Define
   exactly what happens to an existing deployment
   with more than ten active staff and how a paid seat is reassigned. Keep
   Auth as the identity and membership authority.
2. Extend the existing licensing authority to represent one paid bundle and
   issue a compatible signed grant for the same deployment ID to both services.
   Use a versioned receipt and explicit migration for the approved annual
   offline term; keep existing `LP1` receipts verifiable under their original
   seven-day limit.
3. Auth owns the active-staff count and enforces the same ten-person limit for
   both plans in its membership write transactions. Existing users above the
   limit remain active; sign-in, emergency administration and disabling users
   remain available. Test concurrent additions, reactivation, denial and
   recovery. No license server or Admin-only counter participates in sign-in.
4. Connect Admin activation and status to service decisions, including partial
   activation, renewal, expiry and seat-limit messages. Preserve existing
   content access, signing completion and the Sign uncertain-send block.
5. Connect purchase fulfillment through the existing shared billing and
   authority boundaries using idempotent synthetic events first. A verified
   purchase should result in one bundle grant; retries and partial failures
   must not create duplicate grants or reset usage. Currency, tax, refund,
   customer communication and activation handoff need explicit contracts.
6. Rehearse both services, Auth and Admin with synthetic keys, users and
   temporary storage. Cover ten versus eleven concurrent staff, both app
   entitlements, payment/event retries, expiry, renewal, offline policy,
   same-installation restore, clone reissuance and no secret/content leakage.

No production keys, payment-provider calls, real email or deployment are
authorized by this inventory. Hosted platform checks and human accessibility
acceptance remain separate gates.

## Local authority import inventory (2026-12-15)

The requested import source is `lawyerlabs/shared` commit
`9f08570dd81e2a9f9b26d55e33935c9af82f53da`, subtree `layer-licence/`
(last changed at `47be5b5026c22e67744d0ab23e2339e23d3a9153`). It is a
standalone Go 1.26.10 module with its own `go.mod`, `go.sum`, command,
internal mail and client-IP packages, documentation, deployment files and
unit and PostgreSQL integration tests. Preserve the source and notices in an
import-only commit before changing behavior; do not copy local configuration,
secrets or runtime data.

The authority bootstraps six PostgreSQL tables: `licence_grants`,
`email_codes`, `unlock_leads`, `code_apps`, `code_leads` and
`activation_codes`. Activation serializes a grant using an advisory transaction
lock, stores only a code digest, binds the grant to an installation credential,
and treats a same-scope retry as idempotent. Its paid term is currently a
number of days, not an annual calendar anniversary. The `/v1/check` receipt is
a separate one-hour, installation/workspace/module grant and is not the LP2
bundle. Existing routes also serve unrelated billing events and email unlocks;
an import needs to preserve them rather than expose them as Sign/Share-ready.

### Historical licence concern and subsequent boundary decision

The tracked `layer-licence/` subtree contains no licence or notice file. Its
module pins `github.com/lawyerlabs/linchpin` at
`f9a2a164cbba`, whose `LICENSE` is the custom "Linchpin License", with terms
in addition to Apache-2.0. That licence is not in Craft's dependency and
vendored-code allowlist. Repository `AGENTS.md` rule 26 and
`standards/licences.md` require an allowed licence or a merged RFC before
adding that dependency. The provenance and licence of the authority subtree
itself also need a recorded disposition before it is copied.

At the time of this inventory a suitable resolution was an authorized, documented licence grant for both the
subtree and receipt package under an already-allowed licence, or a merged Craft
RFC admitting the actual licence. Verify all transitive licences and preserve
required notices in the import. Merely copying the source locally does not
remove these obligations. The operator subsequently established the `ee/` first-party boundary with the existing Linchpin enterprise licence. The authority is imported there with provenance in the authority's `IMPORTS.md` (outside this repository); third-party licence and notice requirements still apply. It does not yet issue or sell annual Sign/Share licences.
