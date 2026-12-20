# Ontology graph: attachment evidence as MIME-part locator

- Attachment file-name evidence now cites the parent email at
  `Locator::MimePart { path }` — the 0-based child-index path from the
  parsed MIME tree — instead of a fabricated top-level
  `Content-Disposition` header.
- `email::attachments` returns `EmailAttachment { name, bytes, part }`:
  `name` is the raw `Content-Disposition` `filename=`, falling back to
  `Content-Type` `name=`, and is `None` (part still returned) when no
  file-name metadata exists.
- `attachment::ingest_attachment` takes `part: Option<&[usize]>`. With a
  position, the source ID includes it, so same-name/same-hash occurrences
  stay distinct. With `None`, no header or part mention is fabricated:
  pages alone support the fact, and no evidence at all is refused with
  `GraphError::NoMention` before any mutation.
- Synthetic regressions: nested `multipart/related` fixture, fallback
  name, distinct positions, verbatim name, explicit absence.

Verification (isolated `CARGO_TARGET_DIR=~/.cache/linchpin-apps/target-fix-ontology`):
`cargo fmt -p linchpin-graph -- --check`, `cargo clippy -p linchpin-graph
--all-targets --locked -- -D warnings`, `cargo test -p linchpin-graph
--locked` (41 passed). Workspace-wide checks not run for this graph-only
change. No demo/eval integration yet (plan steps 6/11 not implemented).
