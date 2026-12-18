# Share stage 4 readiness

Completed the existing CLI/MCP draft on `feat/share-cli-4c`. Fixed the synthetic test server clock and retained the credential directory for each test. CLI input reads are bounded before allocation; review includes the actual note and complete file digests. Uncertain uploads no longer claim nothing was shared.

The bridge now recovers an explicit retry after stored parts and a lost commit response with the same envelope, key and idempotency key. An integration regression fails on the previous client and passes with the fix. The app and CLI share one runtime credential-path resolver. No operational server, enrolment code or credential is built in.

MCP download output uses `cap-std` directory capabilities rather than path-check-then-write. This is a new direct dependency (4.0.3, MIT OR Apache-2.0 option under the approved licence list); its additional transitive dependencies are capability/IO support, not a new service. A symlink-escape regression verifies refusal before a read-once claim. Native downloads retain digest verification and never overwrite an existing file.

Validation: focused CLI/client tests (18 parser, 9 CLI/MCP integration, 6 client unit, 13 client integration) passed. Package formatting and Clippy are checked separately before the commit. This is local test evidence, not browser/native UI, Windows ACL or deployment acceptance. The original draft predates this continuation; review and fixes were made by the coordinating agent.
