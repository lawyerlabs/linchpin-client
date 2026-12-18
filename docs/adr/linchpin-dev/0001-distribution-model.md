# ADR 0001: Linchpin Word is a distribution of WordCraft, not a separate editor

**Status:** Proposed
**Date:** 2026-12-11

## Context

Linchpin needs a document engine that lawyers can trust:

- DOCX to PDF for e-sign (ADR-016 in lawyerlabs/linchpin is PDF-only because ADR-011's converter was never built);
- signature positions for automatic field placement;
- an editor that knows court documents.

WordCraft (storytold/wordcraft) is a Rust word processor that reads and writes DOCX and ODT. It exports PDF and has
a CLI, an MCP server, desktop builds and a WebAssembly build. It is MIT or Apache-2.0. Its upstream is very active
(about 6,300 commits, daily pushes, roughly 60% of its own "ready for real work" target). Its gap list names
real-world DOCX fidelity and Word-matching pagination as open, and says both matter for legal work.

We forked it as lawyerlabs/linchpinWord. A fork that drifts from upstream would leave us maintaining a Word clone
alone. Every choice below exists to keep the weekly upstream merge cheap.

## Decision

1. **Branches.**
   - `upstream-main` mirrors `storytold/wordcraft` `main`.
   - `linchpin` (the default branch) is upstream plus our layer.
   - A weekly workflow merges upstream into `linchpin` through a PR. Conflicts open an issue instead.
2. **Our code lives beside WordCraft, not inside it.** Legal features go in:
   - new crates `crates/legal-*`;
   - one app `apps/linchpin-word`;
   - docs under `linchpin/`.

   They reach the engine through registered commands and the automation (MCP and control) interface, as
   upstream's rule 14 already requires of panels.
3. **Upstream first.** Anything a non-lawyer could use goes to storytold/wordcraft or storytold/craft-libs as a
   PR. Examples: signature or anchor positions in PDF export, fidelity fixes, compare. Each local edit to an
   upstream file needs one of:
   - a linked upstream PR;
   - a `shortcut:` comment saying why it stays local.
4. **Upstream's rules apply to our layer too.** Read `AGENTS.md`. In particular:
   - clean room: no GPL, LGPL or AGPL source, and no copying another product;
   - Rust only;
   - commands before panels;
   - accessibility;
   - no other company's trademarks in feature names.
5. **Name.**
   - **User-visible name:** "Linchpin Word", used for the window title, app ID, icon and About text in
     `apps/linchpin-word`.
   - **Unchanged:** crate and binary names (`wordcraft-*`), so merges stay clean.
   - **Notices and brand assets:** keep `NOTICE`, `ATTRIBUTION.md` and the licences, and add our own notice
     entry. Do not use the WordCraft or ArtCraft names or brand assets (`docs/brand/`, separately licensed) as
     our product name or mark.
6. **Delivery order.**
   1. Server-side CLI as Linchpin's converter (DOCX to PDF, strict).
   2. The web build embedded in a matter's Files.
   3. The desktop app.
7. **Upstream workflows stay disabled here.** We disable the nightly, release, signing and notification
   workflows through the Actions API, not by deleting files, so merges do not conflict. Only `linchpin-*`
   workflows run.

## Gate

The first feature work waits for the legal fidelity spike (`linchpin/docs/spikes/`), which uses real Ontario
documents. If page counts, court headings, numbering or form tables are not close enough to Word, the first
work is fidelity fixes sent upstream, not legal features.

## Open decisions

- **Licence of the legal layer:** Apache-2.0, matching upstream (simplest, and anything can go upstream), or
  proprietary under Linchpin's `ee/LICENSE` model. Default until decided: Apache-2.0 for anything that could
  go upstream; nothing proprietary is written yet.
- Whether the `apps/linchpin-word` desktop app ships at all, or the web build inside Linchpin is enough.

## Consequences

- One weekly merge PR to review. Most weeks it should merge clean, because we do not edit upstream files.
- Legal features that need engine changes are slower: they wait on an upstream PR or carry a recorded
  shortcut.
- A third stack (Rust and egui) beside Go and Svelte, which needs Rust review capacity.

## Considered options

- **Hard fork, renamed throughout:** a cleaner brand, but every upstream change conflicts. Rejected.
- **No fork, use upstream releases only:** enough for the converter alone. Kept as a fallback if the legal
  layer never needs engine changes.
- **LibreOffice or Gotenberg for conversion:** MPL or LGPL, heavy, and nothing to build lawyer features on.
  It also cannot be read under the clean-room rule, so it stays outside this repository.
