# Build cache locations

## Current entry points

| Owner | Location | Policy |
| --- | --- | --- |
| Local Rust builds | `${XDG_CACHE_HOME:-$HOME/.cache}/linchpin-apps/target` | Use `scripts/cargo-local.sh`; shared across local worktrees. An explicit `CARGO_TARGET_DIR` wins. Cargo serializes concurrent builds. No automatic deletion. |
| Share viewer build | Same local target, or the supplied `CARGO_TARGET_DIR` | `scripts/build-share-viewer.sh` sources the same cache setting. Generated viewer assets remain in the requested output directory. |
| Linux app CI | `.cargo-target` in the checkout | GitHub-hosted `ubuntu-latest` runners. `prepare-apps` restores and saves it with Actions cache, keyed by job, OS, architecture, pinned Rust version and `Cargo.lock`. Only a run that checks all apps saves it. The version is in `.github/actions/ensure-rust/action.yml`. |
| Manual Windows/macOS CI | Checkout `target` plus registry/git downloads | Existing Actions restore/save keys include platform, architecture, compiler, product and lockfile. Keep platform outputs separate. |
| Cargo downloads | `${CARGO_HOME:-$HOME/.cargo}/{registry,git}` | Dependency source/download caches, separate from compiled output. Do not delete to clean a target directory. |
| Rust toolchains | `${RUSTUP_HOME:-$HOME/.rustup}` | Compiler installations, not app build output. |
| Go | `go env GOCACHE GOMODCACHE` | Normal per-user build/module caches. Temporary compiler work is distinct from retained caches. |

The launcher changes only the target environment of the Cargo process it starts.
Bare `cargo`, explicit `--target-dir`, environment overrides and historical scripts
can still choose other locations. Do not assume global configuration was changed.
Do not use RAM-backed `/tmp` for retained compiled output. Choose a disk-backed
user cache if `XDG_CACHE_HOME` is configured to point at temporary storage.

Cargo checks source, dependency revisions, compiler, features and build settings
before reuse. Different configurations/targets can need different artifacts even
inside one directory. Upstream pin updates do not require manually merging or
copying binaries between caches. For parallel local work, let Cargo's lock wait;
use an intentional isolated disk-backed override only when independent builds
are necessary. Never run the CI eviction helper against an active local cache.

## Audit checkpoint — 2026-12-14

Inspected tracked build entry points/workflow definitions, registered worktree
target directories/configuration, host process target overrides, known temporary
and SATA build roots, and all three Linux runner tool-cache roots.

- Located 70 distinct nonempty Cargo target directories across historical
  worktrees, standalone proofs and local build roots. Summed individual sizes
  were about 204 GiB: 123.5 GiB on the Docker SSD, 80.4 GiB on the SATA filesystem,
  and 0.4 GiB on host `/tmp`. Treat this as an inventory estimate, not permission
  to reclaim that entire amount: hardlinks, evidence references and changing
  usage require a cleanup review. Detailed host-local inventory is retained
  outside Git with private machine paths.
- Largest targets included an old PDF integration target (~27 GiB), a legacy
  product-identity target (~20 GiB), old shared-shell validation (~20 GiB),
  branding verification (~19 GiB), and an older Auth pilot target (~14 GiB).
  These are not current default cache locations. No historical target was
  automatically removed or rewritten by this audit.
- CI contained `native` caches of roughly 8.3, 7.5 and 4.2 GiB, plus one legacy
  `admin` cache (~1.8 GiB). The AI workflow fix stops recreating the latter;
  the shared helper retires legacy app directories on its next invocation.
- The helper's 8 GiB budget applies at job start. The observed 8.3 GiB cache will
  be evicted at a subsequent setup; this can cause a cold build. This is not a
  hard peak-size bound, and raising it without host/guest capacity evidence is
  not part of this change.
- A separate inactive 21 GiB Sign cache had filled host RAM-backed `/tmp`.
  It was removed after a process/open-file check; its aliases were redirected
  off RAM storage. The new launcher provides the stable local cache convention.
- Host Cargo registry/git caches were approximately 1.5/1.2 GiB, Go build/module
  caches 9.6/7.0 GiB, and Rust toolchains 2.3 GiB. Runner service-user caches were
  approximately 0.6/1.1 GiB for Cargo and 0.5/2.2 GiB for Go. They are intentional
  tool/source caches, not redundant app targets.

Coverage limits: filesystem discovery was bounded to the inspected roots and
eight levels, stopped at target-cache markers, and excluded unrelated data and
VM storage. Thirty-seven protected locations could not be traversed. This is
not a claim to have inspected every user's private files, every installed tool
or the live contents of the manual hosted platform runners. No active host Cargo
build was found during the snapshot; that observation must be refreshed before
any later cleanup. Old proof commands and recorded artifact paths remain history.

## Safe cleanup

Inventory before deleting, resolve aliases, and check current Cargo/rustc process
environments, executables and open files. Preserve source, credentials, service
state, viewer bundles and required acceptance artifacts. Prefer retiring known
inactive target directories, not generic `/tmp`, Docker volumes or whole user
caches. Rebuild artifacts through Cargo rather than combining old directory trees.
Host free-space monitoring is still required: a sparse CI VM can report guest
free space while its host filesystem is nearly full.
