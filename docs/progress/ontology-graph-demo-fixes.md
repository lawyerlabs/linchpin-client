# Ontology graph demo fixes (base 693fe91)

Demo-only fixes in `ee/crates/graph` (binary `graph-build` and its
integration tests). No changes to the core library, email adapter or
attachment adapter; no pin changes.

- Windows-invalid fixture file name `a<b>&c.eml` replaced with the
  Windows-valid `a&b.eml`; HTML escaping is covered separately by unit
  tests in the binary (all five characters, ampersand ordering, plain
  text unchanged).
- HTML timeline citations now link exact evidence: `path [locator]`
  (header name, page/bbox, line range or cell), derived from each
  event's and abstention's mentions, instead of path only.
- Attachment metadata is ingested without a `doc-convert` dependency:
  `email::attachments` yields name and bytes, the name is reduced to
  its final `/`/`\` component, a SHA-256 hash is recorded, and
  `attachment::ingest_attachment` is called with no converted pages.
  No attachment file is written.

## API adaptation needed from the coordinator (not done here)

`ingest_attachment` with an empty page list still records a
`Page { page: 0 }` header mention for the attachment name. Metadata-only
ingestion should get a locator that does not claim a page (for example
a header/attachment-name locator, or a metadata-only entry point), so
the demo does not fabricate page evidence. Label dedup is staged at
integration and was not changed here.

## Checks

With a per-worktree `CARGO_TARGET_DIR` (the shared cache served a stale
test binary built from another worktree, which briefly made the
pre-existing `known_email_gains_attachment_source...` test appear to
fail; it passes in a clean target):

- `cargo fmt --all --check` — pass
- `cargo clippy -p linchpin-graph --all-targets --locked -- -D warnings` — pass
- `cargo test -p linchpin-graph --locked` — 37 passed (5 bin unit + 32 integration)

No scoring/eval harness exists yet (plan step 11), so no eval gates
were run. Not pushed, merged or PR'd.
