# ADR 0019: Per-module entitlements

**Status:** Accepted by the owner on 2026-12-20 for the design and contract
decisions below. Partly built: `LM1` receipts and module checks exist. Redaction,
batch conversion and the MCP gateway are not built. Implementation contracts, live issuance,
payment, credential use and deployment remain separate approvals; this record
authorizes no live issuance, payment, credential use or deployment.

**External Plugins amendment (lawyerlabs/linchpin-ops#64):** Operator approved on 2026-12-22. See the amendment at the end of this record.

**Draft amendment (lawyerlabs/linchpin-ops#80):** Accepted by the operator on 2026-12-22. See [ADR 0026](0026-draft-app-plugin.md) decision 3 for the `draft` module.

**Free Sign amendment (2026-12-31):** The Sign cap of 5 per UTC month is
superseded. Free Sign now gives ten accepted Sign sends each UTC calendar month, in single-firm mode and in hosted firm mode.
The other caps and limits in this record do not change.

**Date:** 2026-12-18

**Owner decisions:** 2026-12-20 (records all prior open questions)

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

1. **Receipt shape: one `LM1` receipt per module.** Each module gets its own
   receipt, following `layer-licence`'s existing
   `Scope{Installation, Workspace, Module}` model. A receipt carries one
   module `id` from the closed list `sign`, `share`, `redaction`,
   `batch_conversion`, `mcp_gateway`, `chat` and `draft` (ADR 0026 decision 3); `extraction` and `capture`
   are deferred until separately approved. `chat` is receipt-gated with no
   Free allowance until pricing is decided. The new `LM1` envelope uses
   `lm1-` key IDs and the same Ed25519 envelope convention as `LP2`. Its
   strict bounded JSON payload carries `installation_id`, `module`,
   `revision`, `issued_at`, `expires_at` and optional `monthly_limit`.
   `monthly_limit` is a positive integer; absent means unlimited and `0` is
   invalid. The maximum term is five years. `revision` is monotonic per
   `(installation_id, module)` and is a separate domain from `LP2`
   revisions. Verifiers reject unknown module IDs. This replaces the earlier
   multi-module `LP3` proposal: one receipt per module needs no new
   multi-module format, and a module can be issued, renewed or revoked
   without touching the others. A new receipt version, not a new `LP2`
   field, because `LP2` verifiers reject unknown fields by design; changing
   that would weaken a checked rule.
2. **`LP2` stays valid and grants are additive.** Verifiers keep accepting
   `LP2` and map it to modules `sign` and `share`, unlimited, to the receipt
   expiry. Any active verified grant covering a module contributes. A
   per-module receipt cannot shorten, limit or revoke `LP2`-covered Sign and
   Share while `LP2` is valid; module-specific Sign and Share terms take
   effect at `LP2` expiry or renewal. `LP2` and module receipt revisions are
   never compared. After the rollout gate clears, new or renewed Sign+Share
   bundles issue separate `sign` and `share` module receipts; existing
   `LP2` remains valid to expiry.
3. **Module terms and renewal.** Modules have independent terms. Early
   renewal extends from the module's current expiry; renewal after expiry
   starts at activation; each receipt is capped at five years; modules need
   not co-term with each other or with the bundle.
4. **Rollout: request capability negotiation.** New clients request
   module-aware responses using a versioned query or header on
   `/manage/v1/plan` and `/v1/firm/check`. Services omit `modules` entirely,
   including null or empty, unless requested. Old clients keep the legacy
   response and new clients accept either shape. `deny_unknown_fields` stays:
   when returned to a requesting client, `modules` is a known optional field,
   so strict parsing still guards against other drift.
5. **`has_module(id)`.** Add one check in `crates/auth-client` that answers
   whether a module is currently enabled for the deployment from active
   verified grants. Admin UI and `ee/` services use it. Free modules (per-app
   MCP, single-file conversion) never call it.
6. **Firm-mode Sign.** `/v1/firm/check` returns optional module state under
   the same capability request. The hosted signing service is updated in
   lockstep with the authority. Firm-mode Sign reads only its `sign` row and
   stores no local receipt.
7. **Per-module allowance and counting events.** Each module may have a
   monthly limit, counted per deployment per UTC month on the firm server
   that owns the module (redaction: 5 documents on Free). Exhausting it
   returns a refusal the client shows plainly. `validate()` must stop
   hard-coding `Some(5)` for all products and read the limit per module.
   Redaction counts each document once on a successfully committed result,
   using an idempotent reservation at admission that is released on failure
   or cancellation; failed or abandoned work does not count, retries with the
   same key do not recount, and partial batches count only completed
   documents. Batch conversion counts completed converted files the same way.
   MCP gateway and chat have no metered cap in v1; a receipt enables them.
   Activation and renewal never reset usage.
8. **Counter ownership, restore and server-only enforcement.** Only `ee/`
   services enforce entitlements and counts. Open client code reads state for
   display and never decides access. Each owning service keeps its own
   durable ledger, committed atomically with the business effect or through
   a durable idempotent reservation: Share keeps Share's ledger, redaction
   owns redaction's, and conversion and gateway own theirs. No shared
   counter crate is extracted until two implementations prove the same
   needs. The authority receives no document counts. A verified
   same-installation restore preserves deployment identity, receipt
   revisions and ledger; a clone or unverifiable restore fails closed
   pending reconciliation and never silently resets an allowance.
9. **Refusal vocabulary.** New services use `module_not_included`,
   `module_expired`, `capability_not_included`, `allowance_exceeded`
   (HTTP 429 where HTTP) and `entitlement_unavailable` (HTTP 503). Share's
   existing `allowance_exceeded`/429 contract is unchanged; Auth 401/403
   stays separate. Each service maps the shared vocabulary to its transport.
10. **Admin plan panel.** Module rows are named Sign, Share, Redaction,
    Batch conversion, MCP gateway and Chat. States read `Included — expires
    YYYY-MM-DD`, `Free — X of N used this month`, `Allowance used`,
    `Expired`, `Not included in your plan` and `Unavailable`. Unknown or
    unverifiable state is shown as Unavailable, not as Free or paid.
11. **Licensing service boundary.** The service receives licence data only
    (deployment, credential digest, purchase, module list). No document,
    file name or document count leaves the firm server.

For Free Share, the [free offer](https://github.com/lawyerlabs/linchpin-ops/issues/269)
supersedes the five-publication cap. For clients requesting
`capabilities=modules.v1&share_usage=v2`, Share reports the monthly count in the plan snapshot with null `limit` and `remaining`.
The `share` module row reports `free` without allowance fields. When an
explicit LM1 cap applies, the module row reports actual usage, including
usage above the cap, with zero remaining when exhausted. Older clients receive
the legacy wire projection. The service does not enforce the former Free cap.

### What this changes in ADR 0016

- Extends decision 4: modules are enabled one receipt per module, each
  with its own expiry and optional limit. `LP2` remains valid for Sign and Share.
- Extends decision 1: the Free caps become per-module limits. The Sign and
  Share caps (5 per UTC month) and the CAD $100 Sign+Share bundle price are
  unchanged. Prices for redaction, batch conversion and the MCP gateway are
  not decided here. (Sign cap superseded on 2026-12-31: see the Free Sign
  amendment at the top.)
- Extends decision 8: each service verifies the receipt and acts only on
  its own module.

Unchanged: decisions 2 (term arithmetic), 3 (one hosted authority, keys
stay there), 5 (codes), 6 (delivery and credential binding), 7 (Auth
admission before any authority call; new modules need their own
`*.plan.activate` actions), and 9 (staff limit owned by Auth).

## Alternatives rejected

- **Always returning optional `modules` in plan responses.** Shipped clients
  use `deny_unknown_fields` and would reject every response with the field.
  Capability-gated omission keeps them working without a new endpoint.
- **New versioned plan endpoint only (option a).** Old clients would keep
  calling the old endpoint, so the service must run both shapes anyway, and
  new clients gain nothing over capability negotiation. It stays a fallback
  if a shipped client cannot be updated.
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
- Shipped clients keep working because module-aware responses are only
  returned when the caller requests the capability. The request marker
  contract and shared conformance fixtures for `LM1` and the plan `modules`
  row are needed before issuance changes.
- Redaction, batch conversion and the MCP gateway each need a server-side
  counter and module check before they ship. Share keeps its own ledger.
- Remaining details are technical, not open decisions: the exact wire name
  of the capability marker, conformance fixtures, and implementation and
  release qualification.

## Amendment for lawyerlabs/linchpin-ops#64: `external_plugins` module

**Status:** Operator approved on 2026-12-22. Implementation is downstream. It authorizes no issuance, payment, credential use or deployment.

- **Module and receipt.** Add `external_plugins` to the closed LM1 module ID list in decision 1. A valid `external_plugins` LM1 is an installation-bound receipt for one deployment, using the same `lm1-` key IDs, Ed25519 envelope, bounded payload, strict parsing, monotonic `revision` per `(installation_id, external_plugins)` and five-year maximum term. It has **no usage counter and no monthly limit**: `monthly_limit` is absent for this module, and the firm plugin service keeps no metered ledger for it. Reject, do not meter, an `external_plugins` receipt carrying `monthly_limit`. Its Admin plan row, if added, uses the existing inclusive/expired/not-included/unavailable states and never displays a usage count.
- **Issuance boundary.** Operations issuance of `external_plugins` receipts is future work and needs separate approval. Current `LP2` maps only to `sign` and `share` (decision 2) and **does not grant `external_plugins`**. No existing receipt grants it by implication, and this draft defines no price or live issuance path.
- **Service enforcement.** Only the firm plugin service enforces the module server-side. It verifies an active, same-installation `external_plugins` receipt or entitlement on plugin install, enable, installation-key add or replace and every admitted call. Client display never decides access; missing, expired, unverifiable or wrong-installation entitlement fails closed with the shared refusal vocabulary (`module_not_included`, `module_expired`, `entitlement_unavailable`).
- **Expiry and other services.** Expiry refuses new installs, enables, key additions and replacements, and plugin calls. It retains plugin state, keys and backend data. Firm administrators may disable, uninstall, delete keys, export audit events and renew through the management path. Those actions do not grant plugin calls. Renewal follows decision 3 and never resets or invents a usage count. Expiry or absence of `external_plugins` leaves Sign, Share, redaction, conversion, gateway and chat unaffected. Encrypted firm backup and verified restore preserve the entitlement state and plugin protected state under decisions 8 and 11.
