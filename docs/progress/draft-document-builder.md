# Draft: Word file builder and Apply (2026-12-23)

`ee/crates/draft-document` builds the Word file of the six court documents and applies changed
field values to a file that staff edited (ADR 0026, decisions 7 and 8). It uses
`linchpin-draft-contract` and works on bytes in memory. No service or screen uses it yet.

- `build` writes the layout parts, the content blocks and the locked named fields.
- `apply` builds the layout parts again and updates the named fields. It keeps staff text.
- `apply` refuses a file when it would lose something: a changed part, changed prescribed wording,
  a comment, picture or tracked change in a part, or content that the Word reader left out.
- A field that staff copied to a header, a note or a text box is refused, not updated.

Checks: 21 tests with synthetic content, `cargo fmt --check` and `cargo clippy -D warnings`.

The six synthetic files open in the browser editor. Each has one landscape backsheet page.

Not done: a check of the files in Microsoft Word, a lock test of these files, approval by a lawyer,
and the size limit that the caller must apply before `apply`.
