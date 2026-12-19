# T05: production release trust root

- `release.rs` `KEYS` now trusts `release-20261218-b164cfbb` (GitHub `release` secret) and the
  offline `recovery-20261218-82a1f218`. `release-20261215-ab7028ec` is dropped; no private half
  was held. The pilot key stays out of production builds (library test and artifact scan).
- `deploy/firm/release-signer` signs schema-3 manifests from `LINCHPIN_RELEASE_SIGNING_KEY`;
  its test reproduces the Rust-verified interop fixture byte for byte.
- Custody, rotation and leak procedure: `docs/operations/release-signing-keys.md`.

## Open
- No CI job signs a release: it needs the real manifest from T09.
- Custody is a copyable GitHub secret, not KMS; no per-signature audit log.
- No production release has been signed, so acceptance of a real signature is unproven.
- Checks: `cargo test -p linchpin-firm-setup --lib release` (default and `--features production`),
  `cargo fmt --all --check`, `go vet` and `go test` in `deploy/firm/release-signer`.
