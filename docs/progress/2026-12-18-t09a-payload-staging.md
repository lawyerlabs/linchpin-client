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
  - `staging_dir` is opened once as a capability handle (`cap_std::fs::Dir`)
    through a handle on its parent directory, and every create, write, verify
    and link runs relative to that handle, so renaming the path's occupant
    mid-stage cannot redirect a verified payload.
  - Bytes are streamed into a fresh `create_new` temp file with a random
    single-component name (`.stage-<32 hex>.tmp`, from `getrandom`) while hashed
    with SHA-256, with the hard cap `pub const MAX_PAYLOAD_BYTES: u64 = 1 << 30`
    (`StageError::TooLarge`).
  - The streamed digest is compared to the signed `sha256` in constant time
    (XOR-accumulate over 32 bytes); a mismatch removes the temp file and returns
    `StageError::DigestMismatch` with nothing at the final name.
  - On match: fsync, then a hard link to the final name (refuses to replace); an
    existing final file — or a symlink planted at the final name — returns
    `StageError::AlreadyExists` and is left intact. The temp link is removed on
    every path; if that removal fails after a successful staging, a pathless
    `log::warn!` is emitted and the verified artifact still counts as staged
    (failing there would report failure with the final file on disk, and a
    retry would hit `AlreadyExists`).
  - `staging_dir` must already exist and be a real directory;
    `symlink_metadata` + `is_dir` refuses a symlink or any non-directory
    (`StageError::StagingDirectory`). On Unix the opened handle's device/inode
    (`Dir::dir_metadata`) is compared against the pre-open `symlink_metadata`;
    an occupant swap or relink between the two is refused.
  - `StageError` carries no paths, digests or raw system errors (all I/O maps to
    `StageError::Storage`).
  - Internal `stage_with_cap` is the shared streaming path; `stage` passes
    `MAX_PAYLOAD_BYTES`. The oversize test drives it with a tiny cap.
- `apps/firm-setup/src/payload/tests.rs` (new): good payload stages and digest
  matches; tampered byte rejected and leaves no file; unknown role rejected (and
  a file-name-shaped role is not accepted); oversize rejected and leaves no file;
  existing final file not replaced; symlinked staging dir rejected (unix);
  a symlink planted at the final name is refused and neither followed nor
  replaced and its target is untouched (unix); a directory swap performed after
  the handle is opened leaves the verified file in the opened directory and the
  swapped-in directory empty.
- `apps/firm-setup/Cargo.toml`, `Cargo.lock`: add `cap-std = "4.0.3"` to
  firm-setup. It is already a workspace dependency (`crates/share-client`), so
  the lock gains only the new edge for firm-setup; no new package is resolved.
  cap-std is the safe, cross-platform capability-handle API, so no `unsafe` is
  added (the workspace forbids it outside `crates/linchpin-windows-store`).
- `apps/firm-setup/src/release/tests.rs`: new `pub(crate)
  synthetic_v3_payloads([&str; 3])` builds a verified schema-3 release with
  supplied payload digests, reusing the existing test signer and
  `verify_configured_test` seam (test-only key; works under every feature set).
- `apps/firm-setup/src/lib.rs`: `pub mod payload;`.

## Checks run (T09a origin)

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
- The final step is a hard link in the opened directory; it relies on the staging
  filesystem supporting atomic hard link, as the existing `prepare/outcome.rs`
  journal already assumes `NamedTempFile`.
- `stage` does not check `release.is_published()`; the caller decides whether a
  verified release is eligible to apply.
- The staging directory is opened once and all later steps are relative to the
  handle, so the path-swap TOCTOU of the earlier path-based version is closed.
  Residual (out of contract): the final link and temp cleanup are by name inside
  the opened handle, so a writer that can also replace the temp name inside the
  directory could still interfere; the caller must own `staging_dir` with
  protected ancestry. The installer must still re-check the staged file before it
  runs it.
- Windows: junctions and directory symlinks at the staging path are refused
  (reparse-point attribute check); everything else uses the same cap-std/std
  path as unix. The handle identity compare is unix-only — cap-std's
  handle-based Windows identity accessors require a nightly cfg. This crate
  was not built for a Windows target here; Windows CI proves compilation.

## Follow-up (handle-relative staging)

The follow-up closes the review item above: `stage` now opens `staging_dir` once
as a `cap_std::fs::Dir` and creates the `create_new` temp file, streams, verifies,
fsyncs and hard-links the final name relative to that handle. The random temp
name is unchanged in spirit. Tests added: a symlink planted at the final name is
refused without being followed or replaced; a directory swap performed after the
handle is opened leaves the verified file in the opened directory.

Follow-up checks run in this worktree (`scripts/cargo-local.sh`):

- `test -q -p linchpin-firm-setup --locked --lib`: 177 passed.
- `test -q -p linchpin-firm-setup --locked --features production --lib`: 179 passed.
- `clippy -q -p linchpin-firm-setup --all-targets --locked -- -D warnings`: clean
  for default and `production`.
- `fmt --all --check`: clean.

Not run here: `windows-pilot` feature; any Windows target build.

## Second follow-up (re-review fixes)

The handle-relative re-review found that `Dir::open_ambient_dir` follows the
final path component on Linux (`O_DIRECTORY | O_PATH`, no `O_NOFOLLOW`), so a
symlink swapped in at the staging path after the pre-check could redirect the
open, and the post-open re-stat went through the path again instead of the
opened handle. Fixed in `payload.rs`:

- The final component is now opened through a handle on its parent
  (`parent_dir.open_dir(name)`), so it is resolved by cap-std's contained open
  (which refuses targets outside the parent) rather than ambient path
  resolution.
- Identity verification now compares the opened handle's device and inode
  (`Dir::dir_metadata()` via cap-std's unix `MetadataExt`) against the
  pre-open `symlink_metadata`; the path is never re-resolved after the open.
  An occupant swap or relink between pre-check and open lands on a different
  inode and is refused. Ancestry above the parent remains the caller's
  contract (protected-ancestry trust boundary in the module docs).
- Temp-removal failure after a successful staging no longer returns
  `StageError::Storage` (that reported failure while the verified artifact
  existed, and a retry hit `AlreadyExists`); it logs a pathless warning and
  reports success. Removal still runs on every path, success or failure.

Second follow-up checks in this worktree (`scripts/cargo-local.sh`), all
passing: `fmt --all --check` clean; `clippy -p linchpin-firm-setup
--all-targets --locked -- -D warnings` clean for default and `production`;
`test -p linchpin-firm-setup --locked --lib` 177 passed (default), 179
(`production`). Not run here: any Windows target build.

## Third follow-up (path decomposition and Windows reparse points)

The second re-review round found two defects in the parent-handle open:

- A staging path whose `parent()` is empty (relative single component, e.g.
  `staging`) or which has no final name (`.`, `/`, trailing `..`) could not be
  opened at all. Fixed by extracting `open_staging_dir`: a named final
  component with an empty parent resolves the parent as `.` (same directory);
  a path with no final name has no swappable component, so it is opened
  directly with ambient authority. Both fallbacks are covered by new tests.
- The Unix handle identity check has no Windows counterpart on the pinned
  stable toolchain: cap-std gates its handle-based `volume_serial_number` /
  `file_index` accessors behind a nightly-only cfg. Worse, a junction or
  directory symlink at the staging path passes `is_dir()` on Windows (unlike a
  unix symlink) and the contained open would follow it. Windows now refuses
  any reparse point at the staging path outright via stable std
  `MetadataExt::file_attributes` (`FILE_ATTRIBUTE_REPARSE_POINT`) before
  opening. Residual documented limit (`shortcut:` in `payload.rs`): a plain
  (non-reparse) directory swapped in inside the parent between pre-check and
  open is not caught on Windows; upgrading would compare
  `BY_HANDLE_FILE_INFORMATION` via the existing `winsafe` dependency.

Third follow-up checks in this worktree (`scripts/cargo-local.sh`), all
passing: `fmt --all --check` clean; `clippy -p linchpin-firm-setup
--all-targets --locked -- -D warnings` clean for default and `production`;
`test -p linchpin-firm-setup --locked --lib` 179 passed (default), 181
(`production`) — including the two new path-decomposition tests. Not run
here: any Windows target build — Windows CI proves the `cfg(windows)` block
compiles.

## Fourth follow-up (Windows swap refusal)

The Windows CI trust gate (`windows-installer.yml`) ran
`payload::tests::staging_survives_directory_replacement` for the first time and
failed with a sharing violation (OS error 32) at the test's own
`fs::rename(&staging_path, &moved_path)` inside the `AfterOpen` callback: the
directory swap that test simulates is only possible on unix, because Windows
refuses to rename a directory while an open handle lacks delete-sharing. The
refusal is the protection; the test now pins it. `cfg`-split inside the
callback: `#[cfg(unix)]` keeps the swap and asserts the verified file landed in
the moved-aside directory with the real staging directory left empty;
`#[cfg(windows)]` asserts the rename is refused and no `moved` directory exists,
then that the verified file landed in the real staging directory. The failure is
asserted as `is_err()`, not by error code (a relation, not a constant). Unix
semantics are unchanged. Not run here: any Windows target build — the Windows
arm is proven only by CI (`windows-installer.yml` trust gate), not locally.
