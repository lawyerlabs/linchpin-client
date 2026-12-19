# Backup recovery key, scheduled verification and restore (T06b/T06c, library only)

Adds three Linux-testable library primitives to the synthetic fixture module in
`deploy/firm/backup/`, on the manifest capture path from T06a. No scheduler
wiring, no Windows, no production keys, no live state.

## What changed

- `recovery.go`: `GenerateRecoveryKey` returns an in-memory X25519 identity and
  a printable recovery sheet (age identity string plus a short SHA-256 checksum
  line). `ParseRecoverySheet` accepts the identity back and rejects a wrong
  checksum or non-sheet text.
- `verify.go`: `VerifyLatest` finds the newest published `*.age` archive,
  authenticates and digest-checks it offline with `snapshot.VerifyManifest`, and
  returns a `Status` (verified, archive date, stale). Distinct errors
  `ErrNoKey`, `ErrNoArchive`, `ErrCorrupt` (including oversize, read through the
  snapshot bound) and `ErrAmbiguous` (two archives tied for newest); none
  reports verified.
- `restore.go`: `Restore` authenticates and digest-checks the whole archive into
  a scratch directory under the target before touching it, then replaces the
  target's entries by rename, moving everything displaced into a fresh
  `.previous-<random>` directory per restore (no generation is overwritten).
  A failure during the swap is rolled back; a stop mid-swap or failed rollback
  leaves a pending marker and later restores refuse with `ErrRestorePending`.
  A failure after the swap commits returns `ErrRestoreCommitted`, not a
  rolled-back error.
  Reserved names in a manifest are refused.
- `backup.go`: moved the `readDir` helper into production code (it is now used
  by `VerifyLatest` and `Restore`); deleted the now-duplicate `helpers_test.go`.
  The helper's body and signature are unchanged, so existing tests still compile
  and assert the same behaviour.
- Tests added: `recovery_test.go`, `verify_test.go`, `restore_test.go`.
- `README.md`: added the T06b/T06c library section and revised the implemented
  vs fixture-only and remaining-gaps text. Still not production: no schedule
  wiring, no persisted verification state, no production key custody, no
  second-hardware restore drill.

## Checks run (from `deploy/firm/backup/`)

- `gofmt -l .` — no output (clean).
- `go vet ./...` — no output (clean).
- `go test -count=1 ./...` — all packages pass
  (`linchpin.local/firm-backup-fixture`, `.../rehearsal`,
  `.../rehearsal/service_state_age`, `.../snapshot`).
- `go test -race -count=1 ./...` — all packages pass.
- `git diff --check` — clean.

## Safeguard-removal spot check (not a full mutation suite)

- Neutralising the failure-path scratch cleanup in `restore` makes
  `TestInterruptedRestoreLeavesTargetUnchanged` fail (leftover `.scratch-*`).
- Replacing the move-aside rename with a delete makes
  `TestRestoreKeepsPreviousData` fail (no retained sibling).
Both mutations were reverted before the final runs above.

## Limits

- The restore swap is one rename per entry, not a filesystem transaction.
  Returned errors are rolled back; a process crash mid-swap is detected (pending
  marker) and blocks further restores, but needs manual recovery.
- Callers must own the roots exclusively; `os.Root` does not lock, and the race
  detector run is not proof of filesystem race safety.
- Review fixes (2026-12-18): retained-generation overwrite, partial-swap
  rollback and retry blocking, bounded archive read, tied-newest refusal. Tests
  added: repeated restore keeps every generation; failure after each rename rolls
  back; incomplete restore blocks retry; oversize and tied archives refused;
  post-commit failure reported as committed and blocks retry; foreign
  `.scratch-` entries retained. The retained directory is synced after the
  marker is created. Scratch kept on incomplete rollback is not test-injected.
- `VerifyLatest` has no persisted state, so the reported date is the newest
  archive's mtime, and it verifies only what it reads.
- Fixture-only: synthetic manifests, in-memory keys, no destination policy, no
  Windows durability, no live quiescence.
