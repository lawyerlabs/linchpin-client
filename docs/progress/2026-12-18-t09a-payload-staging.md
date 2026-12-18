# Payload staging (T09a)

`payload::stage` streams one signed schema-3 release payload into a caller-vetted
local directory, verifying it against the signed digest before it appears under
its final name. Linux-testable only; no download, Authenticode, MSI build or
Windows install is involved.

## What changed

- `apps/firm-setup/src/payload.rs` (new)
  - `pub fn stage(release: &VerifiedRelease, role: &str, source: impl Read,
    staging_dir: &Path) -> Result<PathBuf, StageError>`.
  - `role` must be one of the signed payload roles in this verified release
    (`setup`, `docs-msi`, `credential-store-provisioner`); anything else is
    `StageError::UnknownRole`. The final file name is a fixed constant derived
    from the role (`setup.exe`, `docs.msi`, `credential-store-provisioner.exe`),
    never from the caller or the manifest, so no input can traverse the path.
  - Bytes are streamed into a fresh `tempfile::NamedTempFile` in `staging_dir`
    (`create_new`, random name) while hashed with SHA-256, with the hard cap
    `pub const MAX_PAYLOAD_BYTES: u64 = 1 << 30` (`StageError::TooLarge`).
  - The streamed digest is compared to the signed `sha256` in constant time
    (XOR-accumulate over 32 bytes); a mismatch deletes the temp file and returns
    `StageError::DigestMismatch` with nothing at the final name.
  - On match: fsync, then `persist_noclobber` (link, refuses to replace); an
    existing final file returns `StageError::AlreadyExists` and is left intact.
  - `staging_dir` must already exist and be a real directory;
    `symlink_metadata` + `is_dir` refuses a symlink or any non-directory
    (`StageError::StagingDirectory`).
  - `StageError` carries no paths, digests or raw system errors (all I/O maps to
    `StageError::Storage`).
  - Internal `stage_with_cap` is the shared streaming path; `stage` passes
    `MAX_PAYLOAD_BYTES`. The oversize test drives it with a tiny cap.
- `apps/firm-setup/src/payload/tests.rs` (new): good payload stages and digest
  matches; tampered byte rejected and leaves no file; unknown role rejected (and
  a file-name-shaped role is not accepted); oversize rejected and leaves no file;
  existing final file not replaced; symlinked staging dir rejected (unix).
- `apps/firm-setup/src/release/tests.rs`: new `pub(crate)
  synthetic_v3_payloads([&str; 3])` builds a verified schema-3 release with
  supplied payload digests, reusing the existing test signer and
  `verify_configured_test` seam (test-only key; works under every feature set).
- `apps/firm-setup/src/lib.rs`: `pub mod payload;`.

## Checks run

`scripts/cargo-local.sh` (cargo 1.100.1), all passing:

- `test -q -p linchpin-firm-setup --locked --lib`: 156 passed (was 150; +6).
- `test -q -p linchpin-firm-setup --locked --features production --lib`: 158 passed.
- `test -q -p linchpin-firm-setup --locked --features windows-pilot --lib`: 159 passed.
- `clippy -q -p linchpin-firm-setup --all-targets --locked -- -D warnings`: clean
  for default, `production`, `windows-pilot`.
- `fmt --all --check`: clean. `git diff --check`: clean.

Only synthetic content and the deterministic test key are used; no production
key, secret or trust root was added or changed.

## Open items and limits

- Not done (out of scope for this lane): payload download/feed, Authenticode
  verification, MSI build, and any Windows install or apply step. `stage` writes
  and verifies a file only.
- The oversize test exercises the shared capped streaming path with a small cap,
  not a 1 GiB write; the constant value is not itself behaviourally asserted.
- The final `persist_noclobber` is a link/rename in the same directory; it relies
  on the staging filesystem supporting atomic link/rename, as the existing
  `prepare/outcome.rs` journal already assumes.
- `stage` does not check `release.is_published()`; the caller decides whether a
  verified release is eligible to apply.
- Open (review): staging is path-based. The caller must use a private staging
  directory whose parents no other account can rename; handle-relative opens
  and re-checking the staged file before it runs are still to do.
