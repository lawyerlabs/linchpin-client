# Graph step 11: annotated corpus and scoring harness

- New detached crate `ee/crates/graph/eval/` (`linchpin-graph-eval`),
  not added to the workspace: 10 synthetic matters (21 `.eml`, 6 with
  attachments) with per-matter `gold.json`, and a scorer that takes any
  `Graph` plus per-email latencies and reports entity/relation F1,
  event-date and participant accuracy, unsupported rate, abstention
  rate/recall, and p95 latency against the plan §7 gates.
- Body/attachment gold facts (`body_facts`) are pending model
  integration: reported, excluded from scoring, and `gate_applicable`
  is false while any are pending, so no gate pass is claimed. This is
  not a spike result (step 12).
- Checks: eval crate tests 5 passed; `linchpin-graph` tests 28 passed;
  clippy `-D warnings` clean for both; fmt check clean.
