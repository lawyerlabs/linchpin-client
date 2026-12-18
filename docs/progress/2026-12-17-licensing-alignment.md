# Licensing alignment: root notices and the ee/ boundary

**Date:** 2026-12-17
**Branch:** `docs/licensing-alignment` (off `prepare/linchpin-core-extraction`)

## Why

The root licence files carried inherited WordCraft/ArtCraft text that named the
wrong owner and left the Linchpin brand less protected than the inherited brand.
The `ee/` licence boundary also drifted: the Share deployment grant was an
unnumbered block, so it was lost on the outside-core branch.

## Changes

- `LICENSE-MIT`: added `LawyerLabs Inc. and the Linchpin contributors` as a
  copyright holder for first-party code. The inherited `ArtCraft Team and the
  WordCraft contributors` notice is retained verbatim (MIT notice retention).
- `NOTICE`:
  - product identity now reads **Linchpin**; the inherited WordCraft/Craft block
    is kept under an "Inherited WordCraft and Craft material" heading;
  - added a Linchpin brand/trademark carve-out (name, wordmark, wheel mark),
    mirroring the existing ArtCraft carve-out, and pointing at `ATTRIBUTION.md`
    for per-asset provenance;
  - the ArtCraft carve-out no longer points at the absent
    `docs/brand/LICENSE-brand.txt` in this repository; it now names the file as
    distributed with the upstream WordCraft source;
  - removed three font entries (`Source Sans 3`, `Source Serif 4`,
    `JetBrains Mono`) whose font files and OFL texts are not in this repository;
    Inter is recorded as used through the Craft default font stack.
- `ATTRIBUTION.md`: stated the `ee/` exception (first-party `ee/` files are not
  open source, governed by `ee/LICENSE`); dropped removed
  `services/signing/*_test.go` from the native-submission provenance row.
- `ee/LICENSE`: promoted the Share deployment grant to numbered section 7 and
  renumbered Circumvention to section 8; section 2 and section 8 now reference
  sections 6 **or 7**; removed the stale `ee/assistant/` and `ee/finance/`
  path examples from section 6 (those modules are not in the tree).

## Not changed

- Root MIT/Apache for everything outside `ee/` is intended and unchanged.
- `NOTICE` still references `services/ai-workflows/adminui/NOTICE`; this is
  correct on this branch. The approved `ai-workflows` move to `ee/` must update
  that path in the same commit as the move.

## Verification

- `git diff --check` clean.
- Docs-only change; no Rust/Go checks affected.

## Limits

- This is drafted wording, not legal advice. Counsel signs off the final text
  before it is relied on.
