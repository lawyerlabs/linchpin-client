# Ontology graph: clickable HTML evidence links (base 9aece9b)

Demo-only change in `ee/crates/graph` (`graph-build` binary and its
integration tests). No changes to the core library, email adapter or
attachment adapter; no pin changes, no secrets, no push/merge/PR.

- Plain-text `<cite>path [locator]</cite>` text is now a clickable
  `<cite><a href="#evidence-…">path [locator]</a></cite>` link. The
  anchor is a deterministic SHA-256 of the graph source ID plus each
  locator component (NUL-separated), never the file name, so it is
  stable across rebuilds and safe for any file name. The file name
  appears only as HTML-escaped link text; the href carries no name,
  path or URL.
- A new `Evidence` section lists one `<section id="evidence-…">` per
  distinct (source, locator) pair cited by events or abstentions,
  with the escaped path, locator label, source ID and kind — the same
  data as `graph.json`.
- All locator types are preserved: header name, page with/without
  bbox, line range and sheet cell (unit tests cover each anchor and
  label; the integration test exercises header cites end to end).
- Regression first: `build_html_cites_are_clickable_evidence_links`
  failed against the plain-text rendering (no Evidence section), then
  passed after the change. It also checks every cite is a link, every
  link target exists exactly once, and two builds produce identical
  HTML.

## Shared-cache failure

The previous demo run (see `ontology-graph-demo-fixes.md`) saw a stale
test binary from the shared cache briefly make a pre-existing test
appear to fail. This run used a fresh isolated
`CARGO_TARGET_DIR=$HOME/.cache/linchpin-apps/target-fix-ontology-links`
(not the shared `target` dir), so every artifact was built from this
worktree: the new regression failed only for the intended reason, and
the full suite then passed. The stale-binary symptom itself was not
reproduced — reproducing it would require another worktree's artifacts
in the shared cache, which was left untouched.

## Left to the coordinator

Future MIME locator API integration (a locator type for MIME parts)
is not done here; `evidence_anchor`/`locator_label` will need a new
variant arm when that API lands. The `Page { page: 0 }` header-mention
caveat for metadata-only attachments from the previous fragment also
remains open.

## Checks

All with `CARGO_TARGET_DIR=$HOME/.cache/linchpin-apps/target-fix-ontology-links`
via `scripts/cargo-local.sh`:

- `cargo fmt --all --check` — pass
- `cargo clippy -p linchpin-graph --all-targets --locked -- -D warnings` — pass
- `cargo test -p linchpin-graph --locked` — 41 passed (8 bin unit + 33 integration)

Workspace-wide checks were not run (change is confined to the
`linchpin-graph` binary and its tests). No scoring/eval harness
exists yet (plan step 11), so no eval gates were run.
