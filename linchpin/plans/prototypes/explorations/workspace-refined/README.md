# Consolidated responsive workspace study

Mode: Operate. Current design candidate after the owner agreed on 2026-12-14 to consolidate the three directions into one workspace: document context as the foundation, guided Sign preparation and a distinct read-only review state. The earlier direction studies are historical comparisons. This study does not establish native visual acceptance or new product capabilities.

Open `index.html` (served at `/workspace-refined/`). The study controls switch Sign/Admin and load explicitly synthetic examples. Changing application preserves each application's in-memory state; Load example intentionally replaces only study data. Dark appearance is available. `?embed=1` hides the external study controls for captures.

## One workspace, task-specific composition

- **Sign preparation:** narrow windows open on recipients, with only Recipients/Fields section navigation and a single context-appropriate next action. Message and destination note use disclosure. Desktop keeps document context, preparation and field tools together. When the renderer is unavailable, useful preparation occupies the centre instead of a large empty preview.
- **Document:** metadata-only, with the exact native limitation stated. No illustrative paper substitutes for a renderer. Document identity stays in its local header.
- **Review:** one read-only summary. Review checks recipients/assignments, focuses missing information and takes an in-memory snapshot only when valid. Editing invalidates that snapshot. No sending capability is introduced.
- **Recovery:** failed-save examples retain edits, block close and focus Retry. Resume/Discard pauses editing. Close requires an explicit keep/delete choice. No actual file is saved, deleted or uploaded.
- **Admin:** current task, service availability and backup readiness have distinct responsibilities. An example availability response cannot promote backup readiness. Evidence requirements are read-only guidance; unavailable service connections stay disabled.
- **Shared visual language:** Geist, quiet supporting surfaces, compact local headers and the first-party app-linchpin floating-dock arrangement. Destination icons sit above labels; item boundaries are soft, with visible focus and selected state. Supporting desktop panes may be collapsed independently. No authenticated account controls are invented.

## Examples

Sign: `?app=sign`, `?app=sign&state=ready`, `?app=sign&state=failure`, `?app=sign&state=resume`, `?app=sign&state=empty`.

Admin: `?app=admin`, `?app=admin&state=failure`, `?app=admin&state=unavailable`.

These are synthetic UI examples, not native operations or production qualification. The HTML/CSS/JavaScript is design material, not a new production toolkit. Preserve the product models and use fitting Craft components/tokens when implementing the accepted design.

## Provenance and evidence

Source, copy and layout are original Linchpin work under MIT OR Apache-2.0. Original geometric SVGs reuse the first-party direction-study shapes. No app-linchpin implementation or third-party product artwork was copied. Geist loads the already verified ignored cache in `../workspace-directions/fonts/`, with original-source pin/hashes/notices recorded in `../../current/`. No font binary is added.

Screenshots are paired with browser accessibility trees under ignored `evidence/` in the served directory; `checks.json` records verification. They do not establish Windows/macOS, native accessibility-adapter or end-user screen-reader qualification. The technical/design handoff is `linchpin/docs/ui-foundation/responsive-consolidation-brief.md`.

For a fresh checkout, use the approved fetcher in `../../current/` to obtain the pinned fonts, then copy its three verified WOFF2 files into the ignored `../workspace-directions/fonts/` cache. The served preview already has this cache. No font binary is committed.
