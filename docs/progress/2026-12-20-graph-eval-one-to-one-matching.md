# Graph eval: one-to-one matching and unassessed predictions

- Detached evaluator only (`ee/crates/graph/eval/`); no graph crate,
  pin, or other-branch changes.
- Scoring is now one-to-one (multiset match): duplicate predicted
  entities/relations/events cannot match the same gold fact twice, and
  event-date/participant accuracy is bounded by `max(gold, predicted)`
  so duplicates cannot inflate it above 1.0.
- Evidence support is assessed only on matched facts, counted once per
  fact. Unmatched predictions are reported separately as
  `unassessed_facts` (Report and Counts, plus aggregate mean), are
  excluded from `unsupported_rate`, and block `meets_gates()`.
- Events match by label, preferring date/participant agreement, so a
  wrong-date event is assessed as incorrect rather than dropped.
- Adversarial regressions (6 new tests) cover duplicate entities,
  duplicate events, unsupported-rate dilution, empty-mention double
  counting, wrong-date events, and gate blocking on unassessed
  predictions.
- Fixture provenance/licence documented in
  `ee/crates/graph/eval/fixtures/README.md` (hand-generated in Step 11
  commit `e598460`, synthetic only, `ee/LICENSE`).
- Checks: eval tests 11 passed; clippy `-D warnings` clean; fmt check
  clean. `cargo run` report spot-checked for `unassessed_facts: 0` on
  the deterministic corpus. Not a spike result (step 12).
