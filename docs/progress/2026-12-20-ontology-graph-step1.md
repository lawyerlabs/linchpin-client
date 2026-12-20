# Ontology graph step 1 (2026-12-20)

Current state: `ee/crates/graph` (`linchpin-graph`) is a step-1 data model only.
Sources, mentions, typed entities, relations, dated events (exact/day/range/
relative), and abstentions, with `graph.json` round-trip. No extractor, no
corpus, no model calls. The earlier scaffold/spike note was superseded in-commit
by this data-model implementation and is removed.

Rules enforced at construction: no mention, no fact; only Core/Approved types
are recorded; relative dates resolve only from a known anchor day, else held
as `NoAnchor`. 19 tests pass (11 original step-1 tests plus 8 hardening tests).

Review-driven hardening: `from_json` now validates version, non-empty mentions
against known sources, usable types, finite confidence/Bbox values, and
iterative (non-recursive) anchor-cycle detection, returning `GraphError`.
`to_json` returns `Result`; collection fields are private with read-only
accessors.

Not yet done: extraction, corpus, and any evaluation spike.
