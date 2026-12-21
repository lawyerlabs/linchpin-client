# Ontology graph hardening port (2026-12-20)

Ported the trust-boundary hardening from `d8ed604` (step-1 branch) onto the
integrated graph at `795e58f`, adapting rather than overwriting the
email/MIME/attachment, structured, timeline, demo (`graph-build`) and
detached eval callers that had evolved since.

- `Graph` collections are private, with read accessors; `*_mut` accessors
  exist only so adversarial eval fixtures can build graphs the validated
  `add_*` constructors would merge or hold. Internal modules in the same
  crate keep using the fields directly.
- `to_json` is fallible (`Result<String, serde_json::Error>`).
- `from_json` returns `GraphError` and validates: version, non-empty
  mentions citing known sources, usable entity/relation types, finite
  confidence in `0.0..=1.0` and finite bbox coordinates, and acyclic
  relative-anchor chains with a known base (`CyclicAnchor` for cycles,
  `InvalidJson` for dangling anchors). The same mention checks now run
  in the shared `check_mentions`, so all `add_*` constructors enforce them.
- `resolve` is iterative and overflow-checked (`checked_add`), cycle-safe
  via a visited set, preserving the existing behaviour for valid chains.

Regression tests added in `tests/it/main.rs` cover self-anchor and
two-event anchor cycles, dangling anchors, empty mentions, unknown
sources, proposed types, wrong version, malformed JSON, out-of-range
confidence, and non-finite confidence/bbox on construction.

Checks (isolated `CARGO_TARGET_DIR` under `~/.cache`, not `/tmp`):
`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`
and `cargo test --locked` pass for both `linchpin-graph` (72 tests) and
the detached `linchpin-graph-eval` (13 tests). Smoke: `graph-build` on
the synthetic thread fixtures wrote `graph.json` (7 events) plus both
timelines; `linchpin-graph-eval` over the synthetic corpus scored 10
matters with entity/relation F1 1.0 and unsupported rate 0.0.

Remaining: none from this port. Body-text extraction remains pending
model integration, as before; eval gate applicability is unchanged.
