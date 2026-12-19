# cutover backup-fixture flake — root cause and fix

## What changed
- `apps/firm-setup/src/cutover/driver/backup_fixture.rs`: new `spawn_child` helper
  that retries `Command::spawn` up to 100×1 ms on `io::ErrorKind::ExecutableFileBusy`;
  `Fixture::start` now calls it.
- `apps/firm-setup/src/cutover/driver/backup_fixture/tests.rs`: new deterministic
  regression test `start_retries_a_transiently_busy_fixture_executable`.

## Root cause
`Fixture::start` execs a freshly written script while another test thread's pre-exec
forked child still holds an inherited write descriptor on that script (Rust files are
`O_CLOEXEC`, so the child keeps the write description until it `exec`s). `exec` then
fails `ETXTBSY` while any write description is live. That window widens under load,
which is why the failure looked load-sensitive. The pre-existing
`rejects_short_late_and_repeated_operations` 30 ms `TimedOut` assertion is sound and is
unchanged.

## Evidence
- Lane: DeepSeek V4.1 Flash, orchestrator-verified and independently reviewed
  (read-only pass reported all clean).
- Mechanism repro: holding the exec target open for writing forces
  `ExecutableFileBusy`; without the retry 3800 spawn failures, with the retry 0. The
  new test forces this deterministically (holds the fd, releases after 30 ms).
- Documented prior occurrence: `docs/progress/2026-12-18-341-real-enrolment.md:9`
  records the same `ExecutableFileBusy` (`Text file busy`) in this module.
- `fmt --all --check` clean; `clippy -p linchpin-firm-setup --all-targets` clean;
  `test -p linchpin-firm-setup --lib` default: 204 passed (203 baseline + 1 new);
  target test 0 failures across 120 loaded runs.

## Limits
- The live intermittent failure was not reproduced at will; the fix targets the
  documented `ETXTBSY` and is proven by the forced-race test, not by reproducing the
  live flake.
- The 100×1 ms retry bound is heuristic; a write description live longer than ~100 ms
  would still fail. `spawn` is documented as unbounded by the caller's deadline.
