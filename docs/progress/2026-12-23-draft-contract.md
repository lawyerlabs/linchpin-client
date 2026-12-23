# Draft contract v1

`linchpin/contracts/draft/` defines the fields, layout parts, block rules and release list for Draft
(ADR 0026, lawyerlabs/linchpin-ops#82). `ee/crates/draft-contract` applies them.

- The fixtures cover the six document types with synthetic text. LegalX's own checker accepts them and
  wrote their digests. The crate computes the same digests.
- Each invalid content file and value in `fixtures/vectors.json` fails with its own code.
- One proceeding fills all six document types.

Not done: a lawyer has not approved the field list, the release has no approved content, and no code
builds a DOCX from the contract yet.
