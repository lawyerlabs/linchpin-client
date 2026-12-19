# T04a.3 — verified credential/configuration resume (pure decision module)

- `apps/firm-setup/src/prepare/resume.rs` adds a pure decision for the durable
  artifacts a non-idempotent preparation step writes: the three service
  credentials, `/fixture/web.json`, and the imported `/fixture/firm.credential`.
  `Artifact` names the five boundaries; `Observation` is what the seam found
  (`Missing` / `Verified` / `Conflict`); `decide` maps that to
  `Create` / `Reuse` / `FailClosed`.
- `Seam::observe` is the only place that talks to a service: it performs the live
  verification the pure policy cannot — an existing credential's audience and
  product-installation binding against Auth, the Web configuration's install and
  deployment ids, or the imported licence's deployment and origin. `decide` never
  performs I/O.
- `resume` obeys the policy: `create` runs only when nothing is present, so an
  existing file is never overwritten (credential issuance stays create-only);
  a `Verified` artifact is reused byte-for-byte; a `Conflict` is preserved and
  the run stops with `Error::Conflict(artifact)`. `licence.credential_file` is
  never regenerated. `plan.admission` is a separate credential and is untouched.
- Declared `#[cfg(any(windows, test))] pub mod resume;` in `prepare.rs`, mirroring
  `staff_journal`, so it compiles under `cfg(test)` on Linux and on Windows.

## Wired into the pilot (this change)

- `staff_journal::gap(events) -> Option<Artifact>` names the durable artifact a
  fail-closed gap is about. It mirrors `next_step`'s gap arms: it first validates
  the history is a valid `ORDER` prefix (and each payload), then maps the next
  expected event — `WebCredentialPersisted` → `WebCredential`,
  `SignCredentialPersisted` → `SignCredential`, `ShareCredentialPersisted` →
  `ShareCredential`, `WebConfigurationPersisted` → `WebConfiguration`. An
  interrupted fixture prepare and any non-prefix history return `None`.
- `staff_pilot::next_or_gap(events)` replaces the planner call in `start`'s
  preparation loop. Where `next_step` returns `Err(SavedState)` it calls
  `gap_error`, which offers a named artifact to the seam through
  `resume::resume`; an unnamed gap (fixture prepare) keeps `SavedState`. A
  conflict becomes `PilotError::Conflict(artifact)`, a failed creation
  `PilotError::Operation`.
- `resume::PilotSeam` is the pilot's seam and returns `Observation::Conflict`
  for **every** artifact. This is deliberate honest fail-closed, not a
  placeholder: no prepare-time verifier exists. Auth is not running while
  preparation runs, firm Setup has no verify CLI and no auth-client dependency,
  and T04a.3 permits reuse only after verification. So every existing artifact is
  preserved and the run stops naming it, rather than being reused unverified or
  overwritten. Upgrade path: replace `observe` with a real Auth status check or
  helper verification when one exists; the decision stays in `resume`.
- `linchpin-bootstrap.rs` keeps its Windows `PilotError` matches exhaustive:
  `run_stack` gains a `Conflict` recovery arm (a preserved file, distinct from a
  mismatch); `run_device` combines `SavedState | Conflict` since
  `tailscale_device::connect` never observes a named artifact, so the handling
  and its recovery message are identical.

## Tests

- Per durable boundary, over `Artifact::ALL`: `Missing` creates exactly once,
  `Verified` reuses without creating, `Conflict` fails closed.
- Byte-for-byte preservation: a sentinel file plus a `create` closure that would
  overwrite it; on `Conflict` the closure never runs, `resume` returns
  `Error::Conflict`, and the file is unchanged. Run for all five artifacts.
- A failed `create` is reported once as `Error::Operation`.
- `PilotSeam` observes `Conflict` for every `Artifact::ALL` entry (Linux-only,
  no Docker or Windows).
- `gap` over representative tails: each of the four durable gap positions names
  its artifact; the fixture-prepare gap, a valid non-gap prefix, the full
  history, an out-of-order history and a malformed payload all return `None`.
- A fake in-memory seam drives the decision tests; no Docker, Windows or
  network.

## Checks (Linux)

- `cargo fmt --all --check`: pass.
- `cargo clippy -p linchpin-firm-setup --all-targets --locked -- -D warnings`:
  pass (default, `--features production` and `--features windows-pilot`).
- `cargo test -p linchpin-firm-setup --locked --lib`: pass (default and
  `--features production`).
- One first-run default `--lib` failure was unrelated and flaky:
  `cutover::driver::backup_fixture::tests::rejects_short_late_and_repeated_operations`
  panicked with `ExecutableFileBusy` ("Text file busy", `tests.rs:79`) — a temp
  script written and executed concurrently. It passed alone and on the re-run;
  not touched by this change.

## What only Windows CI can prove

`staff_pilot.rs` is `#[cfg(windows)]` and the bin's `windows` module is
`#[cfg(windows)]`, so none of the following compiles on this Linux host; they are
checked only by Windows CI. Every Windows-only assumption:

- `staff_pilot::next_or_gap` / `gap_error`: the `resume::resume(&resume::PilotSeam,
  artifact, || Err(resume::Error::Operation))` call and the `Err(Conflict(_))` /
  `Err(Operation)` / `Ok(())` mapping, and the loop scrutinee
  `match next_or_gap(journal.events())?`.
- The `use super::{... resume, ...}` import and every `resume::` path.
- `PilotError::Conflict(resume::Artifact)` exists only under
  `#[cfg(any(windows, test))]`; the bin's match arms pattern-match it only on
  Windows (on Linux the binary is the `#[cfg(not(windows))]` stub).
- The exact new arms: `run_device` `Err(PilotError::SavedState |
  PilotError::Conflict(_))`, `run_stack` `Err(PilotError::Conflict(_))`.
- The fixture gaps `staff_journal::gap` returns are unchanged on Windows; only
  the pilot's reaction to them moved from `SavedState` to a named `Conflict`.

## Open

- No live verifier, so the pilot still cannot reuse a verified artifact: it fails
  closed and names the file for the operator. Implementing an Auth status check
  or a helper verification (mapping to `Observation`) is the remaining work; the
  policy in `resume.rs` and its Linux tests already cover it.
