# Core extraction: drop dangling licensing references

**Date:** 2026-12-17
**Branch:** `fix/core-licensing-refs` (off `prepare/linchpin-core-extraction`)

## Why

`prepare/linchpin-core-extraction` removed the licensing authority
(`ee/services/licensing/`, commit `29f9124a4`), but several live documents and
one rehearsal script still named that path or its provenance file
`ee/services/IMPORTS.md`. On the core branch those paths do not exist, so the
links were dead and `deploy/firm-stack/rehearse_signed.py` would fail (its
`go test ./cmd/licensing` step ran with `cwd` inside the missing subtree).

## Changes

- Moved the licensing-dependent signed-boot proof out of core:
  `deploy/firm-stack/rehearse_signed.py` and its two overrides
  `compose.signed-rehearsal.yaml` and `compose.candidate-rehearsal.yaml` are
  removed from this branch. They already exist, unchanged, on
  `prepare/linchpin-outside-core`, which carries the authority, so no
  outside-core change is needed.
- `deploy/firm-stack/README.md`: the "Signed offline boot proof" section now
  points at the checkout that carries the authority instead of naming in-repo
  paths that no longer exist.
- `docs/adr/linchpin-dev/0015-firm-container-stack.md` and
  `0016-annual-licensing.md`: the Linchpin API is described as the existing
  **hosted** licensing authority; the dead `ee/services/licensing/...` link is
  replaced with a phrase, per the `29f9124a4` convention for removed hosted
  paths.
- `linchpin/contracts/firm-apps/workflows/annual-plan-proposed.md`,
  `linchpin/plans/annual-licensing-remaining-work.md` and
  `linchpin/plans/annual-plan-licensing-inventory.md`: same rewording for the
  authority path and its `IMPORTS.md` provenance file.

## Not changed

- Historical progress fragments under `docs/progress/` keep their original
  paths; they record what was run, not current links.
- Outside-core keeps its wording: `ee/services/licensing/` and
  `ee/services/IMPORTS.md` exist there, so those references are not dangling.
- Other dangling classes on this branch are a **different** removed-subtree
  cause and are out of scope here: `services/signing/` (absent; ~12 files,
  including `AGENTS.md` and `docs/operations/signing-prototype-install-handoff.md`)
  and `scripts/test-plan-usage.py` (absent; referenced by
  `deploy/firm/rehearsal/*.py` and four `scripts/*.py`). These need their own
  scoped change.

## Verification

- `git diff --check` clean.
- No remaining `ee/services/licensing` or `ee/services/IMPORTS` reference in any
  live (non-`docs/progress/`) file.
- No remaining reference to the three removed firm-stack files except the
  README section that now describes them as living in the authority checkout.
- Docs-only plus a script removal; no Rust/Go check is affected on this branch.

## Limits

- The `services/signing` and `scripts/test-plan-usage.py` dangling references
  remain on this branch and are reported, not fixed, here.
- Merging into `prepare/*` triggers no base-branch CI, so this is not
  CI-verified as a whole tree.
