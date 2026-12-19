# T04a.2b — resumable staff-stack journal

- `apps/firm-setup/src/prepare/staff_journal.rs` owns `staff-stack`: ordered
  intent/result events, a pure `next_step(events)` planner (out-of-order,
  duplicate or ambiguous history → `SavedState`), a random stored
  `helper_suffix`, and read-only adoption of a legacy record only when its
  binding matches and it holds all three installation ids.
- The planner validates each event's payload with the same rules as the disk
  parser, so a malformed id in an otherwise well-ordered history also fails
  closed. A legacy `Opened` carries the locked file, so its exclusive lock is
  held for the whole startup while the legacy bytes are never written.
- `FixturePrepareStarted` is recorded before the prepare helper, which
  regenerates the CA and keys. `FixturePrepareStarted` without `FixturePrepared`
  is a fail-closed gap (`SavedState`), so an interrupted prepare is never
  re-run.
- `staff_pilot.rs` (Windows only) drives the planner. `AuthInitStarted` is
  recorded before Auth init; a retry runs `auth-server resume-init`, never
  `fresh-init`. Containers are inspected and adopted by deterministic name and
  are never removed or overwritten; leftover helpers fail closed. Helpers are
  never removed on any outcome, including attach failure or timeout: the
  leftover deterministic name makes an interrupted step fail closed, and a
  recorded result lets a resumed run skip the step.
- Every start re-validates the supplied deployment, licensing origin and
  credential against the saved fixture licence before services begin, including
  `Step::Done` and the legacy path. `import_licence` is non-overwriting: the
  fixture helper compares the saved licence and, on a mismatch, exits non-zero
  without touching `firm.credential`; on a match it leaves it unchanged.
- `auth-server resume-init` is read-only: no directory, database or key is
  created, the schema must be current, and it returns the existing id only for
  exactly one firm and one active matching administrator.

## Checks

- Linux: `linchpin-firm-setup` tests and clippy (default, `production`,
  `windows-pilot`); `linchpin-auth-server` tests; `fmt --check`.
- Not run locally: `staff_pilot.rs` is `#[cfg(windows)]` and is compiled only
  by Windows CI.
- `linchpin-auth-server` clippy fails on unchanged `router.rs:276`
  (`cognitive_complexity`), tracked for its own PR.

## Open

- The licence comparison runs only inside the fixture container (Windows
  path); there is no Linux seam, so the "changed deployment/origin/credential
  each refuse without mutation" case has no local test.
- Helpers are left in place after each run, so helper containers accumulate;
  accepted for the synthetic pilot.
- Read-only recovery does not replay a WAL left by a crashed writer.
- Fresh-run `inspect` failure maps to `SavedState` (was `Operation`).
- Step 3 (T04a.3 credential reuse) not started.

- Web configuration also records `WebConfigurationStarted` before its helper rewrites `/fixture/web.json`; an interrupted write fails closed.
