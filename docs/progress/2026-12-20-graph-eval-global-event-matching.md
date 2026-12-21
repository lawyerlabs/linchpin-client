# Graph eval: global one-to-one event matching within a label

- Detached evaluator only (`ee/crates/graph/eval/`); no graph crate,
  pin, or other-branch changes.
- Event-to-gold pairing is now a global optimum per label (DP over the
  gold mask): date-correct first, then participant-correct, then
  matched count. Predictions are sorted deterministically (resolved
  date, participant names, id) and ties keep the lexicographically
  smallest gold assignment, so an early ambiguous prediction can no
  longer steal the gold an exact later prediction needs. A
  deterministic greedy fallback covers degenerate labels with more
  than 22 gold events.
- Evidence evaluation is preserved: matched events are assessed once
  against the gold entry they are globally paired with; unmatched
  predictions remain `unassessed_facts` and excluded from
  `unsupported_rate`.
- Adversarial regression `ambiguous_event_does_not_steal_later_exact_match`
  (synthetic): failed before the fix (participant accuracy 0.0,
  unsupported rate 1.0), passes after (0.5 / 0.5, unsupported 0.0).
- Checks (isolated `CARGO_TARGET_DIR=$HOME/.cache/linchpin-apps/eval-fix-ontology`):
  `cargo fmt --check`, `cargo clippy --all-targets --locked -D warnings`,
  and `cargo test --locked` for the detached eval crate: 12 passed.
  Not a spike result (step 12).
