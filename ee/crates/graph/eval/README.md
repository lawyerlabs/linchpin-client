# linchpin-graph-eval — Step 11

Synthetic annotated corpus and reusable scoring harness for
`linchpin-graph` (`docs/plans/ontology-graph.md` §6 step 11, §7 gates).
All fixtures are synthetic, hand-generated, `example`-domain only.
Provenance and licence: see `fixtures/README.md` (maker, Step 11
commit, `ee/LICENSE`).

## Layout

- `fixtures/corpus/<matter>/` — 10 matters, 21 `.eml` threads, 6 with
  base64 attachments (pages split on form feeds), plus `gold.json` per
  matter: header-scored entities/relations/events/abstentions and
  `body_facts` (body/attachment facts only a step-9 body extractor can
  produce) kept pending, never scored as pass or fail.
- `src/lib.rs` — gold loading, deterministic candidate builder
  (`build_matter`), `score(gold, graph, latencies)`, `p95_ms`, gates.
  The scorer takes any `Graph`, so a model pipeline plugs in by
  producing a graph and per-email latencies.
- `src/main.rs` — prints the per-matter + aggregate report as JSON.

## Run

```sh
cargo test --manifest-path ee/crates/graph/eval/Cargo.toml
cargo clippy --manifest-path ee/crates/graph/eval/Cargo.toml --all-targets -- -D warnings
cargo run --manifest-path ee/crates/graph/eval/Cargo.toml
```

Detached from the workspace on purpose (own `[workspace]` and lockfile);
integrate into the workspace only when the operator decides.

## What this does and does not prove

Scores 1.0 on header gold prove the harness and corpus agree with the
deterministic adapters (steps 1–5). They are **not** spike results and
do not claim the §7 gates for a model extractor: `gate_applicable` is
false wherever `body_facts` are pending, and `meets_gates()` returns
false there. Evidence support checks that a matched fact's mention text
contains the gold `evidence` substring. Matching is one-to-one, so a
duplicate prediction cannot match the same gold fact twice. The
unsupported rate is over matched (assessed) facts only; unmatched
predictions are reported separately as `unassessed_facts` and block
`meets_gates()`, so they cannot dilute the rate or pass a gate.
