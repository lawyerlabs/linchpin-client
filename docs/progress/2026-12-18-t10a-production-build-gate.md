# T10a — secret-free production build gate

Added a `production-gate` job to `.github/workflows/windows-installer.yml`. It runs on pull requests
and pushes to `prepare/linchpin-client` (same path filter as the existing packaging job), on
`workflow_dispatch`, on `windows-2025`, with workflow-level `permissions: contents: read` and no
`pull_request_target`. It uses the same pinned actions as the rest of the file
(`actions/checkout` v7.0.1, `actions/upload-artifact` v7.0.2) and no `storytold/craft-common-actions`
step, matching the existing workflows, which do not use it.

What it does, all secret-free:

- Builds `linchpin-firm-setup`'s `linchpin-bootstrap` binary for `x86_64-pc-windows-msvc` with
  `--locked --release --features production` and `+crt-static`.
- Runs the crate's library tests with the same feature set. The egui/kittest tests in the binaries
  need a display and are not run on this hosted runner.
- Proves trust behavior through the library test `production_verifier_rejects_the_pilot_envelope`
  (compiled only with `production`). As defense in depth, scans the exe (ASCII and UTF-16) and fails
  if the synthetic pilot key id `windows-pilot-5a362ce126c2` is present.
- Path filter includes root `Cargo.toml`, `Cargo.lock` and the `crates/linchpin-theme` path dependency.
- Uploads `FILES.sha256` (exe SHA-256) and `BUILD-INFO.txt` (commit, ref, workflow run URL,
  toolchain, target/flags, features, build time) as the `linchpin-firm-setup-production-gate`
  artifact. It does not sign, package or claim production qualification.

## Production trust mode

The gate builds with `--features production` (protected store plus the non-pilot release verifier;
compile-time exclusive with `windows-pilot`), introduced by PR #4.

## Manual dispatch / default branch

GitHub offers the manual dispatch button only for a workflow present on the default branch, and a
manual run takes the ref selected there (defaulting to that branch); it does not by itself cover
`prepare/linchpin-client`. Documented in a comment above `workflow_dispatch`; the trigger was not
changed.

## Checks run here

- YAML parse (PyYAML `safe_load`).
- `git diff --check`.
- actionlint: not installed in this worktree (reported, not claimed).

## Only hosted CI can prove

- That the pinned Windows toolchain builds and links the production artifact on `windows-2025`.
- That the library tests pass on that runner.
- That the byte-search gate finds the production key and none of the pilot key in the real artifact.
- That the artifact uploads.

This is build-time trust separation, not production qualification. The public root is not an
operator-approved, custodied production root; signing, custody, rotation, revocation, Authenticode
and Windows runtime checks remain separate operator-gated work.
