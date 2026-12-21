# Ontology graph: demo and evaluator adapted to `MimePart` API

No core API changes. `graph-build` and the detached eval harness now
consume `email::attachments` as `EmailAttachment { name, bytes, part }`
and pass `Some(&part)` to `attachment::ingest_attachment`, so attachment
evidence cites the parent email at its exact `Locator::MimePart` path
instead of a fabricated header/page. The demo keeps the cited file name
verbatim (it is only a graph label; no file is written from it) and
skips parts with no file-name metadata; the evaluator likewise skips
nameless parts rather than inventing a label. `locator_label` and
`evidence_anchor` handle `MimePart` (`mime part 0.1`, distinct anchors
per path). The duplicated reason mappings in both callers are replaced
with the canonical `AbstentionReason::label()`.

Tests: `build_ingests_attachment_metadata_with_exact_mime_provenance`
(top-level `[1]`, nested `[0, 1]`/`[0, 2]`, verbatim traversal-looking
name, no fabricated page evidence) and
`build_matter_preserves_exact_mime_part_provenance`.

Verification (isolated
`CARGO_TARGET_DIR=~/.cache/linchpin-apps/target-ontology-integration`):
`cargo fmt --all --check`, `cargo clippy -p linchpin-graph
--all-targets --locked -- -D warnings`, `cargo test -p linchpin-graph
--locked` (55 passed), detached eval `cargo clippy`/`cargo test`
(13 passed), plus synthetic `graph-build` and `graph-eval` smoke runs
on the bundled fixtures. `git diff --check` clean. Not pushed or merged.
