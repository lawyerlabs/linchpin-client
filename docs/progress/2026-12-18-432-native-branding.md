# #432 native icons, product names and saved drafts

The native branding follow-up uses the existing Linchpin RGBA/PNG icon pair for
Sign, Share and Admin windows. User-visible titles, CLI output, errors and paths
now use `Linchpin Sign` or `Linchpin Share`; internal crate and wire identifiers
remain unchanged. Asset attribution and notices record the relocated canonical
assets.

Sign's local draft resolver preserves existing work without a migration. An
existing deterministic `LinchpinSign/drafts` file wins; otherwise the resolver
uses `Linchpin Sign/drafts`. Selection and locking are one operation: the legacy
lock guards selection, and a new-path lock is acquired before that guard is
released. Initial open and Try again both use this operation; Try again retains
the original PDF path and loaded bytes so it re-resolves the current draft path.
Same-window reopen recognizes either deterministic path only for the same
canonical PDF path and digest. That preserves an owned legacy path and live lock
after Discard removes its file; identical bytes at another PDF path do not share
ownership. The resolver does not enumerate, merge or delete a competing draft.
Regression tests cover both paths, a held legacy selection guard with no legacy
draft, new-path contention and retry, stale lock-sidecar residue, and legacy
Discard → reopen with a second opener still blocked.

Focused validation passed:

- The selection-guard regression failed against the previous separate
  resolve/acquire logic by acquiring the new-path lock, then passed with the
  guarded handoff: `scripts/cargo-local.sh test -p linchpin-sign --lib
  a_locked_legacy_selection_guard_blocks_without_locking_the_new_draft --locked`.
- The same-window legacy Discard → reopen regression failed before the fix by
  blocking on the window's retained legacy lock, then passed with path/digest
  recognition: `scripts/cargo-local.sh test -p linchpin-sign --test it
  discarded_legacy_draft_reopen_retains_the_owned_path_and_blocks_another_opener
  --locked`. Red/green logs are `432-legacy-reopen-red.log` and
  `432-legacy-reopen-green.log` in the run-artifact directory.
- `scripts/cargo-local.sh test -p linchpin-sign --lib draft_path_tests --locked`
  — 6 tests passed.
- `scripts/cargo-local.sh test -p linchpin-sign --test it
  blocked_second_opener_spares_the_owner_draft_and_retries_after_release --locked`
  — passed.
- `cargo fmt --all --check`
- `scripts/cargo-local.sh clippy -p linchpin-sign --all-targets --locked -- -D warnings`
- `scripts/cargo-local.sh test -p linchpin-sign --locked` — 14 unit and 91 integration tests passed.
- `scripts/cargo-local.sh check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`
- `scripts/cargo-local.sh clippy -p linchpin-admin -p linchpin-share -p
  linchpin-share-cli -p linchpin-share-workflow -p linchpin-firm-setup
  --all-targets --locked -- -D warnings`
- `scripts/cargo-local.sh test -p linchpin-admin -p linchpin-share -p
  linchpin-share-cli -p linchpin-share-workflow -p linchpin-firm-setup --locked`
  — 11 Admin unit, 29 Admin integration, 15 Share integration, 18 Share CLI unit,
  4 CLI integration, 34 Share workflow and 136 firm-setup unit tests passed.
- `scripts/cargo-local.sh check -p linchpin-share-workflow --target
  wasm32-unknown-unknown --locked`
- `git diff --check`
- Independent full-branch correctness/concurrency re-review approved the atomic
  selection and same-window reopen fix with no findings.

No live native-window/icon inspection, screen-reader session, Windows-only
bootstrap compilation, physical-device check or separate two-process lock
interleaving was performed. The lock regression uses live OS locks in one test
process. Those acceptance gates remain open; static source checks and Rust tests
are not represented as runtime proof.
