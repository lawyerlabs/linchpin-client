# Sign #203 operations prerequisite — state-directory process lease (2026-12-14)

One bounded prerequisite for #203 operations, implemented only in
`services/signing/` (Go). No Rust source or Go dependencies changed; HTTP
routes and semantics are unchanged.

## Behavior

On startup, `configuredHandler` now takes **exclusive process ownership of
`SIGNING_STATE_DIR`** after environment validation and **before any journal
load** (`loadUncertain`/`loadSubmissions` in `newHandlerWithSettings`), and
holds the lease for the process lifetime. The lease is a standard
`syscall.Flock` (`LOCK_EX|LOCK_NB`) on a persistent owner-only sidecar
`service.lock` inside the state directory. Release closes the descriptor and
never unlinks the sidecar; the kernel releases the lock on any process exit,
including SIGKILL and `log.Fatal` paths.

Refusals (fail closed, repair nothing, static error text that never names the
state path or carries credentials):

- second service process over the same directory (`errStateLockHeld`);
- state directory with group/other permission bits, not a directory, or not
  owned by the service user; a missing directory is created 0700 first;
- lock sidecar that is a symlink (`O_NOFOLLOW`), not regular (e.g. a
  directory), has group/other permission bits, or is not owned by the effective service user.

The lock descriptor is opened through Go's `os.OpenFile`, which always applies
`O_CLOEXEC`, so child processes cannot inherit the lease. Non-Linux platforms
are explicitly refused at startup ("not a qualified service platform") while
the module remains buildable for the checked targets (`GOOS=windows` / `darwin` build and
vet verified); no other platform is claimed as supported.

## Files

- `services/signing/statelock_linux.go` (new): flock lease, directory and
  sidecar safety checks.
- `services/signing/statelock_other.go` (new): explicit unsupported-OS refusal.
- `services/signing/main.go`: `main`/`configuredHandler` accept and defer the
  lease release; `stateLockName` and the shared refusal sentinels are declared
  platform-neutrally so tests compile everywhere.
- `services/signing/main_test.go`: updated for the new `configuredHandler`
  signature; the success case uses a private state directory (`t.TempDir()`
  itself is group-accessible here, which the lease correctly refuses).
- `services/signing/service_lock_test.go` (new): two-real-process synthetic
  evidence — a re-executed test binary holds the lease while the test process
  acts as second owner; coordination is a stdio readiness line plus stdin EOF
  with bounded timeouts, no credentials passed. Covered: second-owner
  rejection, release on normal exit, release on SIGKILL, sidecar retention,
  byte-for-byte unchanged prior `submission-journal.json` and
  `uncertain-sends.json`; plus in-process refusal cases (unsafe dir mode,
  symlinked/nonregular/insecure sidecar, missing dir created 0700,
  release-then-reacquire).
- `services/signing/README.md`: lease behavior and qualification limits.

## Checks

From `services/signing/`: `gofmt -l .` (empty), `go vet ./...`,
`go test -race -count=1 -timeout=180s .` (pass, includes the new two-process
lease tests), `GOOS=windows go build/vet` and `GOOS=darwin go build/vet`
(buildability only; no other platform is qualified to serve).

## Limits (unchanged truths, restated in README)

The lease is a **local single-host process lock only**. It is not distributed
locking between hosts, not OS-crash qualification, and not stale-restore
protection: a state directory copied or restored from backup carries no live
lock, and the existing fail-closed recovery rules remain the only safety net.
No other operating system is qualified.

## Orchestrator review fixes

After GLM's implementation finished, review added the missing sidecar effective-UID
check (the directory already had an owner check), used effective UID consistently,
and consolidated unsupported-platform refusal. The existing startup test now
asserts that refusal instead of returning without a check. Linux-only process
tests use a Linux build constraint instead of runtime skips. Helper cleanup
reaps the child on failure; normal and killed exits are checked distinctly,
including SIGKILL status. Second-owner evidence now requires the actual held-lock
error rather than accepting any error. No existing test was deleted or weakened.
Parent-run `go vet ./...` and the full `go test -race -count=1 -timeout=180s ./...`
passed after these fixes, with the real Rust submission probe REQUIRED (all five
client subprocess cases included). Windows/amd64 and macOS/amd64 test binaries
compiled successfully using `go test -c`; neither was executed or qualified to
serve. `git diff --check` passed. Evidence logs are outside Git at
`~/.local/share/linchpin-evidence/sign-phase3-20261214/operations-state-lock/`.
The unsupported-OS behavior and four-line ownership check were also inspected;
a foreign-UID runtime case was not exercised.
