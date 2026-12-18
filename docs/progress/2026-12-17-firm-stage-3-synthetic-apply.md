# Firm setup Stage 3 — signed preparation to synthetic cutover

Bounded #326 integration coverage. This change adds no operator-facing apply
engine, runtime adapter, release protocol or trust root. It proves that the
existing signed-preparation API can feed the existing synthetic cutover driver.

The preparation verifier-injection helpers are now crate-visible so the cutover
tests can use the existing synthetic test verifier. The public `preview` and
`execute` entry points still use `verify_envelope`; production and pilot keys
are unchanged.

The checked-in signed v2 fixture drives these new cases:

- Preparation completes and persists `Prepared` with the exact verified release
  identity, including its manifest hash, before cutover begins.
- A candidate identity that differs from the approved prepared release aborts
  before effects or cutover-journal mutation.
- A healthy candidate runs apply then new-health checks and reaches `Succeeded`.
- An unhealthy candidate runs apply, new-health, rollback then previous-health
  checks and reaches `RolledBack` with `VerifiedRollback` journalled.
- The terminal journal retains the prepared release reference. Recreating the
  driver and attempting the same apply returns `ApprovalConflict` without any
  additional effect.
- A persisted bound attempt observed as `Interrupted` after restart cannot be
  replayed and invokes no effect.

All backup, previous-installation, health and rollback effects remain synthetic.
No production feed credential is available or required for these tests.

## Checks run

- `scripts/cargo-local.sh fmt --all -- --check`
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked`: 116 passed
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked --features
  windows-pilot`: 118 passed
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --locked --
  -D warnings`
- `git diff --check`

Independent review returned APPROVE with no blocking finding. The release
reference used by these tests is a test-local release-id/revision derivation;
production prepared-release-to-cutover mapping remains follow-on work.

## Not performed (no claim)

No authenticated production feed use, live artifact retrieval, Windows run,
WSLC/container execution, crash/power-loss durability proof, live backup or
restore, deployment, credential use or production qualification occurred.
These Linux library/integration tests are not Stage 6 operational evidence.
