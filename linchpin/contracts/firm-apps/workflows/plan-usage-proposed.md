# Sign and Share plan and usage contract proposal

This records the earlier local plan/usage design. For annual terms, LP2 issuance, deployment binding and firm-mode Sign, use [ADR 0016](../../../../docs/adr/linchpin/0016-annual-licensing.md) and [ADR 0015](../../../../docs/adr/linchpin/0015-firm-container-stack.md).

**Note (2026-12-31):** The Sign limit of five in this record is superseded. Free
Sign now gives ten accepted Sign sends each UTC calendar month, in single-firm mode and in hosted firm mode. Share terms are not
changed by this note.

Contract for #246 under #245, based on `0be7e8aa9`. The owner approved the
lifecycle, recovery and permission decisions below. The technical contract
is ready for review before #247–#250. No production receipts, provider
calls or deployment are authorized.

## Reuse and licence review

- The pinned [layer-licence authority][issuer] already issues Ed25519 module
  receipts and separately handles app-scoped email codes. Its paid activation
  and hourly check-in depend on installation credentials and billing-backed
  grants. Its perpetual email unlock is Assistant-only.
- Its pinned [Go verifier][verifier] authenticates the original JSON bytes in
  a two-segment base64url envelope and checks installation, workspace, module,
  revision and validity period. It lacks a version and key ID for this purpose
  and permits an Assistant-only perpetual grant. Preserve the envelope
  technique without accepting a legacy receipt or importing the old Go
  module. The source repository's detected licence is unspecified.
- Proposed implementations use Go's standard `crypto/ed25519` (BSD-3-Clause)
  and Rust's already locked `ring` 0.17.14 Ed25519 verifier (Apache-2.0 AND ISC
  per its crate manifest). Craft allows these identifiers. Verify the
  exact upstream notices and record applicability in `ATTRIBUTION.md` and
  `NOTICE` before making the Rust dependency direct. Use shared wire vectors
  across the two services. No FFI or additional runtime service is needed.
- ADR 0012 governs identity. ADR 0008 and #126 still govern the Sign provider
  boundary and edition qualification. An entitlement can remove the free
  cap only.

## Owner decisions

| Decision | Owner disposition |
| --- | --- |
| Issuance and offline | Manually import a receipt issued by a private issuer with production signing keys kept off deployments. Issue receipts for seven days (604,800 seconds), replace them manually, and accept a verified receipt offline until its expiry. No online refresh or immediate remote revocation in v1. |
| Expiry and transitions | Fall back to Free on verified expiry. Count successful Paid operations in the same durable monthly ledgers. A plan change never resets a ledger. |
| Installation, restore and clock | Generate one random deployment ID and provision it to both services outside Admin. Preserve it on verified same-installation restore. A clone has a new ID and needs a new receipt. Missing or corrupt durable state, detected rollback and unqualified restore require operator recovery before new admission. |
| Authorization | Separate plan/usage read permission from activation permission. Only explicitly authorized administrators may activate. Read scopes and grants are owned by the services and shared Auth. |
| Sign reconciliation | #79/#108 retain ownership. Confirmed acceptance uses its confirmation month. Unknown dispatch stays blocked and uncounted. Accounting after later operator reconciliation remains open. |
| Built-in Share verification | The authorized, service-owned built-in verification is exempt from the Share creation allowance. Ordinary creations count even when their contents are synthetic. Approved by the operator on 2026-12-14. |

## Proposed receipt and activation

Use `LP1.<key-id>.<base64url-payload>.<base64url-signature>` with Ed25519 over
the exact ASCII bytes preceding the final dot. Use a dedicated issuer key
set for this product and look up keys by bounded ID in trusted configuration.
The payload is bounded UTF-8 JSON with an installation UUID, positive
monotonic revision, issue and expiry Unix seconds, and the exact granted
capabilities `sign.unlimited_sends` and/or `share.unlimited_creations`.
Reject unknown versions, duplicate or unknown fields, unsupported features,
future issue times, invalid periods, unknown keys, and wrong installation
bindings. The interval is `issued_at <= now < expires_at`. Reject a period
longer than seven days. At the expiry instant, apply the Free allowance. Sign and Share verify the same format independently. No private key
or Auth identity is in the receipt.

Persist the activated receipt and its highest accepted revision atomically in
the installation configuration under the owning service. An exact retry
returns the current sanitized status. Older revisions or different bytes at
the same revision conflict, and an invalid replacement leaves the current
state untouched. Rotate verification keys by deploying the trusted key set
before issuing against a new key ID. Removing a compromised key invalidates
its receipts when that trust update reaches the installation. Treat an
installed receipt signed by a removed key as unverifiable until an authorized
operator installs a valid replacement or reconciles the state. If one service
key set or activation differs from the other, report their decisions
independently. Never claim an atomic cross-service activation.

## Owner boundaries and admission

| Verified state | New Send / Share publication | Existing content and completion |
| --- | --- | --- |
| Deliberately unactivated Free, or verified expired grant | Enforce the product's five-per-UTC-month allowance. | Independent authorization and product rules apply. |
| Current grant for the product | Remove that product's five-operation cap only. | Independent authorization and product rules apply. |
| Unverifiable entitlement, usage, clock or authority | Refuse new admission as unavailable. | Independent authorization and product rules apply. |
| Permission denied | Refuse independently of plan. | Independent authorization and product rules apply. |

- **Sign** uses #79's service journal, snapshot-bound operation identity and
  reservation/concurrency contract. Preserve provider acceptance, lost
  response recovery, and the durable uncertain-send block. A confirmed send
  counts in the UTC month in which acceptance is confirmed. Do not infer
  acceptance or retry from ambiguous provider data.
- **Share** already authenticates the sender and checks the idempotency key
  inside the SQLite transaction in `Store::commit_share`. At the transition
  from uploading to ready, check allowance and atomically record a durable
  usage event with the publication. Keep a deployment-scoped UTC-month
  record with stable operation identity independent of share deletion or
  retention. Retries cannot add a second event. Uncommitted creations and
  file chunks do not consume allowance. A full allowance can refuse
  publication without breaking existing recipient access.
- The built-in verification exemption applies only to the fixed synthetic
  operation created and controlled by Share after authorization. A caller
  cannot obtain it by marking a normal share as a test. The exemption does
  not override authorization or other service safeguards.
- **Admin** calls private, service-enforced reads and activation operations
  through the shared Auth boundary. Use deployment binding, plan state,
  validity, observation and reset times, optional limit and remaining,
  and authoritative used count or unavailable. No UI-held paid flag,
  database access, inferred zero, receipt echo, credentials, document
  content or recipient links. Discard results after session, installation
  or request changes. Desktop messaging uses the same service decisions.
- **Operations** owns initialization, coordinated snapshots and reconciliation.
  Free initialization must explicitly provision the deployment ID and an empty
  service-owned ledger. Missing state on an initialized deployment is not a
  fresh Free install. Restore
  must include corresponding identity, receipt revision and usage state.
  A saved clock high-water mark can flag backward time against retained
  state. It cannot detect arbitrary rollback of a complete snapshot or
  enforce against an operator modifying the self-hosted services.

[issuer]: https://github.com/lawyerlabs/shared/tree/9f08570/layer-licence
[verifier]: https://github.com/lawyerlabs/linchpin/blob/f9a2a164cbba/pkg/license/license.go
