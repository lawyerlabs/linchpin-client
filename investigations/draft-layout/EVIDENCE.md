# Draft layout and Apply test

Test for lawyerlabs/linchpin-ops#101 and ADR 0026 decision 8. Test code only. All data is invented.

**Date:** 2026-12-22. **Editor:** linchpinDocs browser build from branch `feat/browser-build`, in headless Chromium on Linux.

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
| Editor actions cannot change a locked part | **Fail:** 12 of 47 actions changed a locked part or its lock |
| A damaged document is refused and not changed | Pass: 4 kinds of damage |
| Backsheet stays on one landscape page with three parties on one side | Pass, in the editor's PDF export |
| The three files open in Microsoft Word without a repair message | **Not tested** |
| A lawyer accepts the layout | **Not done** |

## Locks that gave way

| Action | Effect in the saved file | Apply |
|---|---|---|
| Type or paste before the first or after the last character of a locked part | The text becomes part of the locked part | Refuses |
| Insert a table inside a part, or beside a field | The table, or nearby staff text, moves into the locked part or field | Refuses |
| Insert a table row | A row is added | Refuses |
| Bold or align locked text | The format changes | Restores the part |
| Unlock through the Developer command | The lock is removed | Restores the part |

No case lost staff text without a message.

## Findings for the real work

1. **Apply needs the earlier field values.** The file alone cannot show that staff text moved into a locked part. Apply rebuilds each part from the saved values, compares the text, and refuses a difference. The first version did not do this and lost staff text without a message.
2. **The editor needs a fix before staff use it.** It must refuse typing and pasting at the edge of a locked block, and refuse table and format commands inside one. Without the fix, staff can do this by accident, and then Apply refuses.
3. **Hide the Developer tab** in the Draft build.
4. **Staff cannot delete their own paragraph if it holds a locked field.** Decide if a field in editable text can be deleted with its paragraph.
5. **Use a font that the editor includes.** With Aptos, a "Get the Missing Fonts" window covers the document and takes the keyboard.
6. `craft-docx` lost nothing that this test compares. No second DOCX writer is necessary.

## Limits

- Compared with the document model, not byte for byte.
- Ctrl+V was not tested as a key press, because headless Chromium sends no paste event. The paste command was tested.
- The check of a locked part compares its text and table structure. It does not compare pictures or other objects.
- Not tested: Edge, Microsoft Word, tracked changes, comments, footnotes, headers, pictures or long documents.
- The layout is a draft for review. The backsheet has no court location, address, telephone, email or LSO number.
