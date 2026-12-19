# Auth service flaky-test fixes

Two intermittently failing `linchpin-auth-server` tests were root-caused and
fixed. Two further reported flakes could not be reproduced and are unchanged.

## `fresh_init_excludes_other_store_opens_until_initialization_finishes`

- Symptom: a `Store::open` right after a fresh-init `Store` dropped sometimes
  saw the data-directory flock still held and failed as initialization in
  progress.
- Root cause: the flock lives on the open file description, not the fd. A
  concurrent `Command::spawn` (posix_spawn/fork) duplicates the lock fd into
  the short-lived child, which references the same description until it
  `exec`s. Closing the parent's fd alone therefore did not release the lock
  inside that window.
- Fix: `impl Drop for Store` calls `LOCK_UN` on the data-directory lock,
  detaching it from the description immediately regardless of duplicated fds
  (`services/auth/src/store/mod.rs`).
- Regression test:
  `dropping_a_store_releases_the_directory_lock_despite_a_shared_description`
  pins the invariant deterministically with `try_clone` (same shared-description
  semantics as the fork window) instead of racing a spawn. It skips where
  `/run/user/<uid>` is unavailable, since the store requires a session-private
  ancestor.

## `stopped_notice_worker_shuts_down_both_listeners`

- Symptom: occasional EADDRINUSE failures after shutdown.
- Root cause: the test re-bound the two just-freed ephemeral loopback ports to
  prove listener release, racing every other ephemeral-port binder on the host.
  A lost race is not a shutdown defect.
- Fix: the re-bind assertion is removed. `serve_http` resolves only after both
  server futures complete, and each future owns and closes its listener; the
  existing 5-second timeout fails the test if either shutdown hangs
  (`services/auth/src/main.rs`).

## Not reproduced

`manual_recovery_blocks_another_attempt` and
`durable_outcomes_and_pending_survive_reopen` were reported flaky but never
failed across repeated targeted runs before and after the fixes above. No code
changed for them; a recurrence in CI should be treated as a new investigation
with the failing run's output.

## Verification

- `scripts/cargo-local.sh test -p linchpin-auth-server --locked`: full suite
  passes.
- Post-fix stress: 100 consecutive runs each of the two fixed tests, 0
  failures (2026-12-18).
- `fmt --all --check` and `clippy --workspace --all-targets --locked
  -- -D warnings`: clean.
