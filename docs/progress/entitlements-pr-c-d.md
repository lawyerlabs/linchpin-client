# Entitlements PR C + D 3.2 (ADR 0019)

PR C and PR D 3.2 landed on `feat/entitlements-library` on top of PR B,
as one PR into `dev` (#135). Not merged.

## PR C 2.1 — grant storage

- `schema8.sql`: `module_grants` keyed by `(deployment_id, module)` with
  receipt, revision, expiry, `monthly_limit`, SHA-256 receipt digest and a
  per-module clock high-water. The legacy `plan` row is untouched.
- `activate_plan` now dispatches LM1 receipts to per-module storage
  (exact-retry idempotence, revision-only-up, conflict on same-revision
  different bytes, expired activation refused) and LP1/LP2 to the legacy
  path, unchanged.
- `observe_entitlement` combines both additively: a current LP2 grant wins,
  otherwise a current `share` LM1 grant supplies coverage; an expired LM1
  falls back to Free. Stored module rows are re-verified (digest, revision,
  expiry, limit, clock high-water); a bad `share` row is `Unavailable`.

## PR C 2.2 — capability-gated response and allowance

- `GET`/`POST /manage/v1/plan` accept `?capabilities=modules.v1` only;
  other values are refused. Module-aware responses add a single `share`
  row to the unchanged legacy fields. Uncapped grants report `included`;
  capped LM1 grants report monthly usage (`free` / `allowance_used`).
- `record_publication` enforces the LM1 `monthly_limit` on the existing
  UTC-month ledger; activation does not reset it. Legacy `plan_usage`
  output is byte-compatible.

## PR D 3.2 — displays

- Admin `describe_modules` and browser `render_plan_result` render module
  rows with the ADR 0019 wording only when `modules` is present; legacy
  responses render today's text unchanged. Display only: no
  client-side authorization decision.

## Checks run

- `scripts/cargo-local.sh fmt --all --check` — pass
- `scripts/cargo-local.sh clippy --workspace --exclude linchpin-app-sign-module --all-targets --locked -- -D warnings` — pass.
  The excluded crate fails on `dev` too (11 pre-existing `unwrap_used` /
  `expect_used` errors in test code, verified in a detached `dev` worktree).
- `scripts/cargo-local.sh test -p linchpin-share-server -p linchpin-auth-client -p linchpin-admin -p linchpin-app --locked` — pass.
  Full `test --workspace` showed 4 `sign_relay` failures under parallel
  load; they pass on `dev` and on this branch when run alone, so they are
  treated as flakiness, not regressions.
- wasm checks (`linchpin-share-workflow`, `linchpin-sign --lib`) — pass.

## Not done

- External follow-ups: LM1 issuance and capability-gated `modules` in the
  licensing service; `sign` module state in the hosted signing service.
- Rollout stays legacy-default until those ship.
