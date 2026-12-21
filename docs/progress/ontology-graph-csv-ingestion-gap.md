# Ontology graph: direct CSV ingestion gap (documented, not implemented)

Base: `49b023b` (structured review fixes; CSV already caller-parsed).

## Finding

There is no direct CSV ingestion entry point (`bytes` -> graph):
`parse_csv` and `ingest_csv` were removed in `1fe9ae0`, leaving only
`ingest_csv_records` for caller-parsed `CsvRecord`s. Inspection found
no approved reusable CSV parser to build a thin entry point on:

- This workspace has no `linchpin-libs` dependency or pin at all
  (`Cargo.toml`, `Cargo.lock`); the only `linchpin-libs` crates
  available are `doc-convert` and `linchpin-guard` — no CSV parser.
- No `csv` crate (or other CSV parser) appears in `Cargo.lock`.
- Adding a crates.io `csv` dependency here would not be allowed
  without first establishing its licence on the Craft allowlist
  (AGENTS.md rule 26, `standards/licences.md`, not in this repo), and
  rule 9 still puts reusable parsers in `linchpin-libs`, not in this
  crate. The `doc-convert` pin is not involved: this crate does not
  depend on `doc-convert`, and no pin was changed.

So no handwritten parsing was restored and no dependency was added.

## Precise external prerequisite

1. A CSV parser merged on `lawyerlabs/linchpin-libs` `main` returning,
   per record: parsed fields, the 1-based physical start/end line
   range, and the raw record text; handling BOM, LF/CRLF, quoted
   fields, `""` escapes and embedded newlines; rejecting an
   unterminated quote.
2. A separate pin PR (AGENTS.md rule 10 / Linchpin shared libraries):
   add the crate to `workspace.dependencies` at the merged `rev`
   (all `linchpin-libs` crates at one `rev`) and update `Cargo.lock`.
3. Then a thin `ingest_csv` in `ee/crates/graph/src/structured.rs`
   that only parses and delegates to `ingest_csv_records`, hashing
   the bytes itself.

## Regression added

Synthetic fixture `ee/crates/graph/tests/it/fixtures/structured/multiline.csv`:
a quoted field spans physical lines 2-3 (embedded newline, quoted
comma, `""` escapes) and the final record on line 4 has no trailing
newline. Test `csv_multiline_fixture_caller_records_keep_quoted_coordinates`
mirrors the fixture with caller-parsed records and asserts the cited
line ranges `(1,1)`, `(2,3)`, `(4,4)` survive unchanged — the exact
coordinates a future shared-library parser must reproduce from the
bytes. Fixture provenance/licence recorded in the fixtures README.

## Checks

Run with isolated `CARGO_TARGET_DIR=$HOME/.cache/linchpin-apps/target-fix-ontology-formats`
(not the shared cache):

- `cargo test -p linchpin-graph --locked csv_multiline_fixture` — pass (1 passed)
- `cargo fmt --all --check` — pass (after `cargo fmt --all`)
- `cargo clippy -p linchpin-graph --all-targets --locked -- -D warnings` — pass
- `cargo test -p linchpin-graph --locked` — pass (37 passed)

Workspace-wide checks were not run for this crate-scoped change.
No push, merge, or PR. Structured CSV only; ICS/VCF, sheets and
`doc-convert` untouched.
