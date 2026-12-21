# Per-module entitlements PR B: library

2026-12-20. Implements ADR 0019 Phase 1 (1.1 module types + `has_module`,
1.2 shared receipt verifier) on `feat/entitlements-library`.

- `crates/auth-client/src/entitlement.rs` (new): closed `ModuleId` /
  `ModuleState` enums, strict `ModuleRow` with present-or-absent (null
  rejected) optional fields, row validation against `observed_at`, and the
  LP1/LP2/LM1 Ed25519 verifier (`verify`, `verify_module` → `ModuleGrant`).
  `MAX_GRANT_LIFETIME_SECONDS` replaces the LP2-only constant name.
- `plan.rs`: `modules: Option<Vec<ModuleRow>>` (missing → `None`, explicit
  `null` → error); `PlanSnapshot` loses `Copy`; legacy `validate()` unchanged
  when `modules` is absent; `has_module` with LP2 legacy fallback.
  `PlanKind` accepts PascalCase fixture spellings as aliases.
- `ee/services/share/src/entitlement.rs` now re-exports the shared verifier.
  Fixtures `plan-modules-vectors-v1.json` and
  `entitlement-receipt-vectors-lm1.json` copied from `feat/entitlements-fixtures`.
- Callers updated for the `Copy` removal: `apps/admin` (array `from_fn`,
  boxed `Finished::Observed`) and `services/app` (`from_fn` repeats).

## Checks run

- `scripts/cargo-local.sh test -p linchpin-auth-client -p linchpin-share-server -p linchpin-admin -p linchpin-app --locked` — passed.
- `scripts/cargo-local.sh fmt --all --check` — passed.
- `scripts/cargo-local.sh clippy -p linchpin-auth-client -p linchpin-share-server -p linchpin-admin -p linchpin-app --all-targets --locked -- -D warnings` — passed.

Grant resolution (LP2 wins, LM1 never narrows LP2) is PR C; the capability
marker is PR D.
