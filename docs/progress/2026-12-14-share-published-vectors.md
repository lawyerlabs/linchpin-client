# Share published primitive vectors (2026-12-14)

Added `crates/share-workflow/tests/it/primitive_vectors.rs`: three tests with published numerical
vectors for AES-256-GCM (NIST CAVS 14.0, first empty-message Count 0 in `gcmEncryptExtIV256.rsp`), HKDF-SHA256 (RFC 5869 A.1) and Argon2id
(RFC 9106 section 5.3, with secret and associated data).

- Why: secure-share spec §13 names a published primitive conformance gate. The usual testing
  standard says to avoid tests of library behaviour (C5). These tests implement the named gate
  as a documented departure from that SHOULD.
- Scope: they complement the share-v1 end-to-end vectors, which are our own and not published.
  They do not claim to test dependency internals. They do not change any cryptography. The RFC fixture uses 32 KiB only for its published conformance input; production Argon2id remains 64 MiB and the deferred G4 decision is unchanged.
- Provenance: values taken from the public specifications only. Recorded in `ATTRIBUTION.md`.
- No production source, manifest, dependency or fixture file changed.
- Parent review corrected the AES vector provenance: used the original NIST CAVS archive directly instead of a mirrored GCM proposal PDF. The public reference key/IV/tag are test-only numerical data, never operational credentials.
- Root reviewed the code and compared all numerical inputs/results with the original NIST/RFC sources.

Validation on Linux:

```sh
CARGO_TARGET_DIR=<scratch>/linchpin-share-vector-qualification cargo test --locked -p linchpin-share-workflow
CARGO_TARGET_DIR=<scratch>/linchpin-share-vector-qualification CLIPPY_CONF_DIR=/tmp/linchpin-share-clippy-defaults cargo clippy --locked -p linchpin-share-workflow --all-targets -- -D warnings
cargo fmt --all --check
```

All passed: 28 core integration tests (including all three new conformance checks), all-target Clippy with an external empty configuration, formatting and diff checks. No Windows run was started. Sonnet rotating via OpenCode drafted the tests; root corrected the AES source/vector, checked the RFC values and executed validation.
