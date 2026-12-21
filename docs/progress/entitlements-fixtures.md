# Per-module entitlements — conformance fixtures (ADR 0019, Phase 0)

Frozen the contract before any code:

- `linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-lm1.json`:
  13 synthetic `LM1` vectors (valid, capped, expired, wrong installation,
  wrong key prefix, unknown module/field, zero limit, over five years,
  revision zero, issued in future, bad signature). Public keys and signed
  tokens only.
- `linchpin/contracts/firm-apps/fixtures/plan-modules-vectors-v1.json`: 9
  capability-gated `modules` response vectors covering all six row states,
  `has_module` expectations, and strict rejections (duplicate, unknown
  module/field, `null`, inconsistent `remaining`).

Verified: both files parse as JSON; every LM1 payload matches its declared
`receipt` and every signature verifies under its published key except the
deliberate `bad_signature` case.

Next: PR B — module types and the shared `LP1`/`LP2`/`LM1` verifier in
`crates/auth-client`.
