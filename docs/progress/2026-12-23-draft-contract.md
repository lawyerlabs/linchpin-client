# Draft contract v1

`linchpin/contracts/draft/` defines the fields, layout parts, block rules and release list for Draft
(ADR 0026, lawyerlabs/linchpin-ops#82). `ee/crates/draft-contract` applies them.

- Each `court-template/v1` file defines its own fields and rules. The contract holds only the shared
  proceeding fields and the layout parts. No code names one kind of document.
- `resolve` decides what applies, once, for the form, the Word file and the export.
- The fixtures are three documents with synthetic text. The Python checker of the format accepts them
  and wrote their digests. The crate computes the same digests.
- Each invalid content file and value in `fixtures/vectors.json` fails with its own code.

Not done: a lawyer has not approved the field list, the release has no approved content, and
the LegalX library still holds its templates in the first shape.
