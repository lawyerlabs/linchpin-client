# Windows lib tests — byte-exact fixtures and journal lease

Bounded fix for hosted Windows CI (`cargo test --target x86_64-pc-windows-msvc
-p linchpin-firm-setup --lib --features production`), which failed 10 lib tests.

## Fixtures: CRLF checkout invalidated signed bytes

`release::tests::accepts_the_authoritys_shared_v1_vector` and
`v2_interoperates_with_the_go_authority_and_deployment_proposal` read the signed
release envelopes with `include_str!` and verify a signature over the raw file
bytes. The hosted runner checks out with `core.autocrlf=true` and the repo had
no `.gitattributes`, so LF became CRLF and verification returned `Err(Signature)`.

New root `.gitattributes` marks only the signed/digested fixture trees as
byte-exact (`-text`):

- `linchpin/contracts/**/fixtures/** -text`
- `apps/firm-setup/tests/fixtures/** -text`

Grep of every `include_str!`/`include_bytes!` and hashed fixture found no other
byte-sensitive fixture: the entitlement-receipt vectors, share-workflow vectors,
`native-placement-fields.json` and `font-provenance.json` are parsed as JSON, and
the binary assets (fonts, images) are already treated as binary by git. No
repo-wide EOL policy was added.

## Journal: directory handle cannot be opened on Windows

`cutover::journal` opened the directory itself (`File::open(directory)`) for its
advisory lease and for directory fsync. Windows refuses `File::open` on a
directory, so every journal test returned `Error::Uncertain`; the concurrent
fencing test saw zero successful writers instead of one.

Smallest change that keeps the module invariants (exclusive/shared lease fencing,
fail closed, no success when durability is unknown):

- `acquire_lease` locks a dedicated `cutover-journal.lease` file inside the
  directory instead of the directory handle, using the same
  `OpenOptions` + `try_lock`/`try_lock_shared` pattern as `release_state`. Unix
  fencing behaviour is unchanged (same inode, same advisory semantics).
- `sync_directory` is cfg-split like `release_state`: Unix fsyncs the directory,
  Windows returns `Ok(())`.
- Because `tempfile::persist` on Windows is **not** write-through (it uses
  `MOVEFILE_REPLACE_EXISTING` only), the record replace is now a cfg-split
  `durable_replace`: Unix keeps `persist` + directory fsync, Windows uses
  `atomicwrites::replace_atomic` (already a dependency, as in `release_state`).
  This is what justifies the Windows no-op directory sync without reporting
  success when durability is unknown.

No test depended on the directory-handle mechanism, so `journal/tests.rs` was not
changed and no assertion was weakened. `prepare::outcome` and `cutover::driver`
share the pattern but are `#[cfg(target_os = "linux")]`, so they are unaffected.

## Checks run

- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked`: 145 passed
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked --features
  production`: 147 passed
- `scripts/cargo-local.sh test -p linchpin-firm-setup --locked --features
  windows-pilot`: 148 passed
- `scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --locked --
  -D warnings` for default, `production` and `windows-pilot`: clean
- `scripts/cargo-local.sh fmt --all --check`: clean
- `git diff --check`: clean
- `git check-attr text` shows `text: unset` for the signed fixtures; a simulated
  `core.autocrlf=true` `checkout-index` leaves them LF (CR=0) while a control
  source file gets CRLF.

## Residual risk

- Windows was not built here: `ring` needs MSVC `lib.exe`, unavailable on this
  host, so the `#[cfg(windows)]` paths (`atomicwrites::replace_atomic` and the
  no-op directory sync) are compile-checked only on Linux for the `#[cfg(unix)]`
  branch. The Windows branch is copied verbatim from `release_state.rs`, which
  already builds and runs on Windows CI.
- `-text` only takes effect for checkouts made with this `.gitattributes`
  present; an existing CRLF working copy must be re-checked out.
