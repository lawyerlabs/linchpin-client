# T08b cutover journal — durable-boundary tests

## What changed

- `apps/firm-setup/src/cutover/journal/tests.rs`: two tests.
  - `marker_without_record_is_fenced_not_empty` — a marker with no record (the crash
    window between the durable intent marker and the record rename) observes as
    `Interrupted` and fences a new attempt (`Busy`); an unrenamed temporary left by a
    mid-write crash does not change the outcome.
  - `terminal_binding_requires_a_strictly_later_generation_of_the_same_target` — after
    a `Succeeded` or `VerifiedRollback` terminal, only a strictly later generation of
    the same target reopens; equal and other-target bindings are `ApprovalConflict`;
    generation 0 is `InvalidIntent`.

## Durable-boundary matrix now covered

`status` is the only recovery action, so an interruption is modelled by the state a
crash leaves behind (marker present/absent × record absent/pending/terminal):

| marker | record | status | begin |
|--------|--------|--------|-------|
| absent | absent | Empty | Ok |
| absent | pending | Interrupted | Interrupted |
| absent | terminal | Terminal | ApprovalConflict / Ok (later generation) |
| present | absent | Interrupted | Busy |
| present | pending | Interrupted | Busy |
| present | terminal | Interrupted | Busy |

## Evidence

- `fmt --all --check` clean.
- `clippy -p linchpin-firm-setup --all-targets --locked` clean.
- `test -p linchpin-firm-setup --lib` default: **226 passed** (224 baseline + 2 new),
  0 failed. Journal subset: 10 passed.
- Mutation checks (each restored afterwards):
  - Dropping `Terminal::VerifiedRollback` from `begin_bound`'s terminal arm fails only
    the new generation test.
  - Returning `Empty` for an absent record ahead of `status`'s marker check fails the
    new marker test (and `changed_record_and_failed_marker_removal_never_report_success`,
    on the separate corrupt-record path).

## Limits

- `cutover/` is a Linux scratch-fixture state machine with **no production caller**; it
  is not compiled into the installer. Its tests are not deployment qualification (T08b
  acceptance text).
- No production injection seam was added: the journal's `sync` callback always runs
  after the record rename (`write_record_with_sync` calls `durable_replace` first), so
  only state simulation reaches the marker-without-record cell.
