# Draft layout and Apply test

Test for lawyerlabs/linchpin-ops#101 and ADR 0026 decision 8. Test code only. All data is invented.

**Date:** 2026-12-22. **Editor:** linchpinDocs browser build from branch `fix/locked-content`, in headless Chromium on Linux.

## Run

```sh
LINCHPIN_DOCS=<linchpinDocs checkout with dist/web> PLAYWRIGHT_MODULE=<path> ./run.sh <out-dir>
```

It takes two to three minutes. It needs the Rust toolchain, Node, Playwright with Chromium, Python 3 and curl.

## Result

| Gate item | Result |
|---|---|
| Changed values are correct in heading, body and backsheet | Pass |
| Staff text, numbering, formatting and table are the same after Apply | Pass: 6 blocks identical |
| Editor actions cannot change a locked part | Pass with the fixed editor: 47 of 47 actions refused |
| A damaged document is refused and not changed | Pass: 4 kinds of damage |
| Backsheet stays on one landscape page with three parties on one side | Pass, in the editor's PDF export |
| The three files open in Microsoft Word without a repair message | Pass, checked by the operator. The Word version was not recorded. The backsheet changed after this check |
| A lawyer accepts the layout | Accepted, with one change: the third column of the backsheet holds the court, the document name between two lines, and a dynamic contact block. The operator accepted the column. The lines were added after that |

## Editor embedded in a page

`demo/` shows the editor between two app columns, with the field panel on the right. It uses no iframe. `browser/embed.cjs` passed:

- The editor stays in its column.
- Typing goes to the document or to the panel, whichever has the focus.
- Apply changes the heading and the backsheet, and keeps the staff text.
- A refused Apply shows a message and does not change the document.
- The page policy allows no inline script and no other origin. It needs `'wasm-unsafe-eval'` for the editor.

This is a test page, not the Linchpin PWA. Sign-in, the service worker, the PWA page policy and offline use are not tested with the editor.

To open it: `DRAFT_LAYOUT_BIN=<path> python3 demo/serve.py <port> <dist/web>`.

## Editor locks

The first editor build let 12 of 47 actions change a locked part or its lock: typing or pasting at the edge of a part, inserting a table or row, bold, align and unlock. Apply refused 9 of those files and restored 3. No staff text was lost.

The fix is in linchpinDocs, branch `fix/locked-content`. The editor now checks locked content after each command and rolls the command back if it changed. With that build, all 47 actions are refused, and the permitted edits still work.

## Findings for the real work

1. **Apply needs the earlier field values.** The file alone cannot show that staff text moved into a locked part. Apply rebuilds each part from the saved values, compares the text, and refuses a difference. The first version did not do this and lost staff text without a message.
2. **The Draft editor must include the lock fix.** Apply still checks, because staff can edit a downloaded file in Word.
3. **Hide the Developer tab** in the Draft build.
4. **Staff can delete their own paragraph with a field in it.** The operator decided this on 2026-12-22. These fields use the lock `contentLocked`. Fields in a locked part use `sdtContentLocked`. Apply accepts a missing field only in editable text.
5. **Use a font that the editor includes.** With Aptos, a "Get the Missing Fonts" window covers the document and takes the keyboard.
6. **Apply opens a new document in the editor,** so it clears the Undo history. The panel says this.
7. `craft-docx` lost nothing that this test compares. No second DOCX writer is necessary.

## Limits

- Compared with the document model, not byte for byte.
- Ctrl+V was not tested as a key press, because headless Chromium sends no paste event. The paste command was tested.
- The check of a locked part compares its text and table structure. It does not compare pictures or other objects.
- Not tested: Edge, tracked changes, comments, footnotes, headers, pictures or long documents.
- The layout is a draft for review.
