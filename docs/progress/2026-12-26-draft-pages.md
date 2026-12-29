# Draft: the pages at three sizes and in both themes

The proof for the last items of lawyerlabs/linchpin-ops#84. All data is synthetic. The note
`2026-12-26-draft-end-to-end.md` has the tests for criteria 1, 14, 17 and 24.

## Screenshots

The parts `looks-390`, `looks-1050` and `looks-1600` of `scripts/test-draft-browser.py` make
them with the real editor and Draft service. The parts also check that the page fits the window.

| Page | 390 | 1050 | 1600 |
|---|---|---|---|
| Start page, light | [open](evidence/draft-pages/list-390-light.png) | [open](evidence/draft-pages/list-1050-light.png) | [open](evidence/draft-pages/list-1600-light.png) |
| Start page, dark | [open](evidence/draft-pages/list-390-dark.png) | [open](evidence/draft-pages/list-1050-dark.png) | [open](evidence/draft-pages/list-1600-dark.png) |
| Proceeding, light | [open](evidence/draft-pages/proceeding-390-light.png) | [open](evidence/draft-pages/proceeding-1050-light.png) | [open](evidence/draft-pages/proceeding-1600-light.png) |
| Proceeding, dark | [open](evidence/draft-pages/proceeding-390-dark.png) | [open](evidence/draft-pages/proceeding-1050-dark.png) | [open](evidence/draft-pages/proceeding-1600-dark.png) |
| Document, light | [open](evidence/draft-pages/editor-390-light.png) | [open](evidence/draft-pages/editor-1050-light.png) | [open](evidence/draft-pages/editor-1600-light.png) |
| Document, dark | [open](evidence/draft-pages/editor-390-dark.png) | [open](evidence/draft-pages/editor-1050-dark.png) | [open](evidence/draft-pages/editor-1600-dark.png) |

The pages use the shared shell, its font and its colours. They add no component library and no
browser framework. The document editor has its own toolbar.

## Correction

At 390 pixels, **Open** and **Delete** touched each other in the lists. There is now a space
of 8 pixels between them. The `looks` parts check it, and they fail without the correction.

## Sign and Share

These browser tests pass with modules built from the same source: `scripts/test-sign-browser.py`,
`scripts/test-share-browser.py` and `scripts/test-workspace-browser.py`. CI does not run them.
