# ADR 0019: Per-module entitlements

**Status:** Proposed. Not implemented. Needs owner approval before any work,
because it changes the LawyerLabs licensing service (outside this repository)
and the plan format that shipped clients read. It authorizes no live
issuance, payment, credential use or deployment.

**Date:** 2026-12-18

Amends [ADR 0016](0016-annual-licensing.md). Builds on
[ADR 0013](0013-auth-service-admission.md) and
[ADR 0015](0015-firm-container-stack.md). Detail for the current receipt is in
the [annual plan contract](../../../linchpin/contracts/firm-apps/workflows/annual-plan-proposed.md).

## Context

Today there is one paid tier. One `LP2` receipt grants Sign and Share for one
deployment (ADR 0016 decision 4). Its payload carries a fixed `features` list
(`sign.unlimited_sends`, `share.unlimited_creations`), and verifiers reject
unknown fields and features.

`ee/LICENSE` section 6(c) already enables each `ee/` module separately, by a
receipt, credential or licence file from the official LawyerLabs licensing
service. The code does not yet model modules.

On 2026-12-18 the owner decided:

- Enterprise features live in `ee/` and are enabled per module by receipt.
- Planned modules: Share (exists), Sign (exists), redaction (new), batch
  conversion (paid) and the firm MCP gateway (paid).
- Redaction: Free allows 5 documents per month, counted on the firm server.
  Paid adds unlimited documents, batch, a pseudonymise vault, firm name lists
  and audit.
- Per-app MCP and single-file document conversion are free and need no
  entitlement.
- Limits are enforced only on servers (`ee/` services), never in open client
  code. Clients show truthful states (Craft rule 15), such as "Not included
  in your plan" or "Monthly allowance used".
- The licensing service sees licence data only, never documents.

Two code facts constrain rollout:

- `crates/auth-client/src/plan.rs`: `PlanSnapshot` uses
  `#[serde(deny_unknown_fields)]`, and `validate()` hard-codes the Free limit
  as `Some(5)`. Any new field from the service fails every shipped client.
- `ee/services/share/src/store/entitlement.rs`: Share keeps its own plan row,
  `PlanStatus` (Free, Active, Expired, Unavailable) and a server-side
  creation allowance that returns `allowance_exceeded` (429).

## Decision

1. **Receipt shape: one receipt per module.** Each module gets its own
   versioned receipt, following `layer-licence`'s existing
   `Scope{Installation, Workspace, Module}` model. A receipt carries one
   module `id` (closed list: `sign`, `share`, `redaction`,
   `batch_conversion`, `mcp_gateway`), its own `expires_at` and optional
   `monthly_limit` (absent = unlimited). This replaces the earlier
   multi-module `LP3` proposal: one receipt per module needs no new
   multi-module format, a module can be issued, renewed or revoked without
   touching the others, and partial issuance is a normal state, not a
   failure. Verifiers reject unknown module IDs. A new receipt version,
   not a new `LP2` field, because `LP2` verifiers reject unknown fields by
   design; changing that would weaken a checked rule.
2. **LP2 stays valid.** Verifiers keep accepting `LP2` and map it to modules
   `sign` and `share`, unlimited, to the receipt expiry. The authority keeps
   issuing `LP2` to deployments whose clients cannot read per-module receipts.
3. **Rollout order: tolerant clients first (option b).** Step 1 ships
   clients and services that parse an optional `modules` field in
   `PlanSnapshot` and accept per-module receipts, while still working without them. Step
   2, only after those releases are the supported minimum, the service
   starts issuing per-module receipts. Until then it sends today's
   shape.
   `deny_unknown_fields` stays; the field is added as a known optional field,
   so strict parsing still guards against other drift.
4. **`has_module(id)`.** Add one check in `crates/auth-client` that answers
   whether a module is currently enabled for the deployment, from the
   verified plan. Admin UI and `ee/` services use it. Free modules (per-app
   MCP, single-file conversion) never call it.
5. **Per-module allowance.** Each module may have a monthly limit, counted
   per deployment per UTC month on the firm server that owns the module
   (redaction: 5 documents on Free). Exhausting it returns a refusal the
   client shows plainly. `validate()` must stop hard-coding `Some(5)` for
   all products and read the limit per module.
6. **Server-only enforcement.** Only `ee/` services enforce entitlements and
   counts. Open client code reads state for display and never decides access.
7. **Admin plan panel.** Shows one row per module: Included (with expiry),
   Free with used / limit, Allowance used, Expired, or Not included in your
   plan. Unknown or unverifiable state is shown as unavailable, not as Free
   or paid.
8. **Licensing service boundary.** The service receives licence data only
   (deployment, credential digest, purchase, module list). No document,
   file name or document count leaves the firm server.

### What this changes in ADR 0016

- Extends decision 4: modules are enabled one receipt per module, each
  with its own expiry and optional limit. `LP2` remains valid for Sign and Share.
- Extends decision 1: the Free caps become per-module limits. The Sign and
  Share caps (5 per UTC month) and the CAD $100 Sign+Share bundle price are
  unchanged. Prices for redaction, batch conversion and the MCP gateway are
  not decided here.
- Extends decision 8: each service verifies the receipt and acts only on
  its own module.

Unchanged: decisions 2 (term arithmetic), 3 (one hosted authority, keys
stay there), 5 (codes), 6 (delivery and credential binding), 7 (Auth
admission before any authority call; new modules need their own
`*.plan.activate` actions), and 9 (staff limit owned by Auth).

## Alternatives rejected

- **New versioned plan endpoint only (option a).** Old clients would keep
  calling the old endpoint, so the service must run both shapes anyway, and
  new clients gain nothing over a tolerant optional field. It adds a second
  contract to secure and test. Rejected in favour of option b. It stays a
  fallback if a shipped client cannot be updated.
- **Add `modules` to `LP2`.** Breaks every `LP2` verifier, which rejects
  unknown fields.
- **Enforce limits in clients.** Open code can be changed; it would not
  protect the licence and breaks the owner decision.
- **One multi-module receipt (`LP3`).** Couples issuance, renewal and
  revocation across modules and needs a new format. Superseded by the
  one-receipt-per-module decision above, which matches `layer-licence`'s
  `Scope` model.

## Consequences

- `LP2` (Sign+Share bundle) coexists with per-module receipts until
  `LP2` deployments renew or expire; a deployment may hold both.
- Shipped clients keep working only if step 2 waits for step 1 to reach the
  supported minimum. That gate needs a clear release check.
- Redaction, batch conversion and the MCP gateway each need a server-side
  counter and a module check before they ship.

## Open questions

- Should Share's existing counter in `ee/services/share/src/store/entitlement.rs`
  generalise into a shared per-module counter? To verify; not asserted here.
- Does Sign in firm mode (authority plan on each check, ADR 0015 decision 4)
  read `modules` from the same plan response, or need its own change?
- How is "supported minimum client" defined and checked before step 2?
- Which server counts redaction documents, and how does it survive restore
  or clone (ADR 0016 consequences)?
- Can modules have different terms from the bundle, and how do renewals
  combine?
- Exact module ID names (`batch_conversion`, `mcp_gateway`) and the admin panel wording need owner sign-off.
