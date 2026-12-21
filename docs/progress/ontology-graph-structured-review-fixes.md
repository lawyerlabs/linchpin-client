# Ontology graph structured-adapter review fixes

Base: `e8d5878` (step 7 secondary structured adapters).

## Attendance from invitations

`ingest_ics` recorded ORGANIZER/ATTENDEE addresses as event
participants with `attended` relations. An invitation does not prove
attendance, and the relation cited the DTSTART line rather than the
attendee line. Now parties are recorded only from their own
ORGANIZER/ATTENDEE property line, and no `attended` relation or event
participant is created. Regression: `ics_events_cite_lines_and_parties_attend`
asserts empty participants, no `attended` relations, and Alice's party
citing line 10 exactly.

## CSV parser boundary

AGENTS.md rule 9 puts reusable parsers in `linchpin-libs`; this crate
takes no new pin, so `parse_csv` and `ingest_csv` were removed.
`ingest_csv_records` now takes caller-parsed `CsvRecord`s (parsed
fields plus exact physical line ranges) and maps them to graph
facts, the same caller-converts pattern as `SheetCell`s and
attachment pages. ICS/VCF unfolding remains only to locate evidence
lines; graph mapping is isolated in `ingest_event` / `ingest_card`.

Follow-up (separate PR, not done here): add CSV (and later ICS/VCF)
parsers to `lawyerlabs/linchpin-libs`, then move the pin in its own
PR. Until then callers parse CSV.

## CSV final record / line ranges

With the parser removed, the mapping regression
`csv_multiline_and_final_records_cite_exact_line_ranges` proves a
record spanning lines 1-2 and a final record with no trailing
newline (line 3) are both cited exactly as supplied. Empty/blank
record sets are rejected.

## Fixture provenance

`tests/it/fixtures/structured/README.md` now records the maker
(Linchpin contributors, hand-written; CSV via the `ledger_records`
fixture maker in the tests) and licence (`ee/LICENSE`, since the
fixtures live under `ee/`).

## Checks

Run with a per-worktree `CARGO_TARGET_DIR` (the shared cache served
a stale test binary from a parallel worktree):

- `cargo fmt --all --check` — pass
- `cargo clippy -p linchpin-graph --all-targets --locked -- -D warnings` — pass
- `cargo test -p linchpin-graph --locked` — 36 passed

The 3 `set_type` failures seen against the shared cache were a stale
binary; they do not reproduce on a clean target.

Unresolved: no `graph build` CLI or `linchpin-libs` parser yet (plan
steps 6 and the follow-up above). No pin changed, nothing pushed.
