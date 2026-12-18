# Runner-local app CI cache and compiler budget

Sign, Share and Admin keep their existing workflow/job names, triggers,
permissions, cancellation behavior and Cargo check commands. Each Cargo invocation
now uses two compiler jobs; the three Linux runner slots share an eight-vCPU VM.

The local `prepare-apps` composite action gives all three apps one persistent
Cargo target directory **per runner and repository**, under `runner.tool_cache`.
The current pool gives each runner a separate `_work/_tool` directory and executes
one job at a time per runner. Do not configure multiple runner processes with the
same tool-cache directory: cache maintenance assumes that exclusive ownership.

On the first invocation, the helper renames the existing Sign cache to `native`
and deletes the redundant Sign/Share/Admin target directories in that repository's
runner-local cache. It never cleans source checkouts, other repositories' caches,
Cargo downloads, Docker data, credentials or service state. Symlinked cache paths
are rejected before any cleanup. Existing workflows from older revisions may
recreate legacy app caches; a later invocation cleans those again.

At the start of a job, a target cache larger than 8 GiB or guest filesystem free
space below 8 GiB causes that cache to be rebuilt. If free space remains below
8 GiB, setup fails before compilation. This is a job-boundary budget, not a hard
limit on peak build output. It cannot detect the host filesystem filling behind
the VM's sparse disk; host free-space monitoring remains necessary. A cold cache
or a changed feature/toolchain still needs compilation. Shared workspace tests
remain in each app's gate; this change deduplicates cached output, not test
execution. No speedup or storage reduction is claimed without a runner trial.

The runner-specific maintenance uses a local action. This departs from the
craft-common-actions SHOULD: its cache-trim action expects recorded build units,
and its cache-prune action manages uploaded Actions caches. These checks use
persistent local output without an upload/restore step. No new application
dependency, remote cache permission or cache service is introduced.

Local verification:

- Five Python behavior tests passed: migration/reuse, repository isolation,
  persistent low disk, oversized-cache eviction and symlink refusal.
- Executed the actual helper in a disposable directory and verified its
  `GITHUB_ENV` export.
- Actionlint 1.7.11 passed for all three changed workflows with the existing
  `local-ci` runner label declared.
- Compared parsed workflows against the base: every formatting, Clippy, test
  and WASM command is unchanged, and all original path triggers remain present.
- `git diff --check` passed.

The changed workflows have not run on GitHub. No Rust code changed; Cargo builds
and product tests were not repeated locally. A first approved PR run should
record migration, warm-cache behavior, wall time and disk use on the exact SHA.
