# Combined affected-app Rust CI

`Rust apps CI` (`.github/workflows/apps.yml`) replaces the separate Sign, Share
and Admin workflows. Its single `check` job selects affected app groups, then
runs one Clippy invocation and one test invocation for the union of their
packages. All nine packages from the former gates are retained. Shared workspace
tests occur once in that invocation. Formatting, Sign library WASM and Share
workflow/viewer WASM checks remain; native and browser targets still build their
own artifacts. Go service/integration CI and manual Windows/macOS checks are
unchanged.

Selection follows Cargo's workspace-local dependency paths, including development
dependencies. A Sign-only source edit selects Sign; a Share client edit selects
Share and Admin, whose synthetic recipient example uses the client. A shared
theme edit selects all apps. Root Cargo manifest/lockfile, Rust toolchain/configuration
and CI implementation changes select all apps. Deleted or unrecognized non-doc
paths conservatively select all apps. The existing Admin Markdown exclusion is
preserved. No affected app code yields a summary saying no app checks are needed,
not a claim that product tests ran.

The shallow checkout includes two commits. If a push's prior commit is unavailable
or this is an initial push, selection checks all apps. PR selection compares the
event's base with its checked-out merge result, with rename detection disabled
so moves across crate boundaries retain both owners. A failed selector fails the
job; it does not convert unknown selection into a green skipped test run.

## Upstream and compiler upgrades

There is no frozen prebuilt widget binary. Cargo checks the source, resolved
dependency versions/revisions, compiler and build configuration before reusing
output. Updating the approved upstream pin or lockfile selects the combined job;
Cargo fetches/builds the new revision with ordinary locked build commands. The
selector's offline `--no-deps` metadata read works even with an empty Cargo cache.
Changing an upstream branch without changing our pinned revision does not update
our dependency: pin updates remain separately reviewed work under repository rules.

Manual dispatch offers `all`, `sign`, `share` or `admin`, plus **rebuild** to discard
only this runner/repository's compiled app output before the selected checks.
Cargo downloads and other repositories' caches remain intact. This allows a clean
rebuild after an upgrade or a suspected bad cache without disabling checks.

The existing runner-local cache, two compiler jobs and job-boundary disk budget
remain. One combined job may take longer individually; it is intended to reduce
duplicate compilation and queue occupancy. Different features, build profiles and
WASM/native targets can still require distinct artifacts. No measured speedup or
peak-disk reduction is claimed yet. Required-status integrations referencing the
former workflow names need to use the new `Rust apps CI` / `check` gate.

## Verification

- Seven selector behavior tests passed: app-only edits, shared/upstream changes,
  transitive development dependencies, deleted crates, cross-app moves,
  manual/missing-base selection, and Admin docs-only exclusion.
- Six cache behavior tests passed, including explicit rebuild isolation.
- Actual Cargo metadata confirmed Sign-only, Admin-only, Share-client and shared
  theme selection. Actual manual selector execution exported all nine original
  package checks without duplicates.
- Metadata generation succeeded with an empty Cargo home and offline mode.
- All workflow shell blocks passed `bash -n`; Actionlint 1.7.11 and
  `git diff --check` passed.

No product code or dependencies changed. Product suites were not repeated for
this CI-only change, and the combined workflow has not run on GitHub. The first
approved live trial should record exact SHA, selected packages, checks, wall time
and disk use. Per-runner caches still need normal invalidation/eviction; the
workflow does not monitor host space behind the VM's sparse disk.
