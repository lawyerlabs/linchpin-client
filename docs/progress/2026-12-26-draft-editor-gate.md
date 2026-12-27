# Draft: the editor page gate

The proof for the last items of lawyerlabs/linchpin-ops#86. The new parts are in
`scripts/test-draft-browser.py`, and `scripts/test-draft.sh` runs them with all other parts.
All data is synthetic. The note `2026-12-26-draft-end-to-end.md` has the other criteria.

| Item | Part | Result |
|---|---|---|
| A 100-page document opens, takes an edit and is saved | `long` | 172 pages. Open 8 to 14 s, save 1 to 3 s |
| The browser stops during a save, 20 times | `closed-1` to `closed-10` | The last confirmed version opened 20 of 20 times |
| A second visit downloads no editor code | `cached` | First visit 31.9 MB, second visit 0.32 MB and no editor file |
| Typing, deleting, pasting and replacing cannot change a layout part or a locked field | `locks`, `locks-1` to `locks-3` | All 42 locked parts and fields kept their exact text |

The app test `editor_files_are_checked_code_and_the_word_file_does_not_need_them` covers the rest
of criterion 16: names with a hash, compressed files and the cache header.

## How each part works

- `closed-*`: saves a text, types a second text, clicks Save and stops the browser process
  0 to 760 ms later. A new browser must open the confirmed text. The second text is there or
  it is not, because the save arrived or it did not.
- `cached`: uses a browser with a profile on the disk, stops it and starts it again. It counts
  the bytes that the app sends. The browser trusts the test certificate here, because Chromium
  does not keep files that come with a certificate error.
- `long`: adds 900 paragraphs to a new statement of claim. The exported PDF gives the number
  of pages.
- `locks-*`: goes to each paragraph and table cell. It types, deletes, cuts and pastes there
  with the keys. `locks` uses Replace All, and the same keys on all the text. `locks` first
  shows that typing, pasting, deleting and replacing do change the lawyer's own text. After the
  edits, Apply still works.

## Limits of the measurements

The times come from a busy computer that draws with software. There, a key takes 1 to 2 s to
show. The time is almost the same in a long and a short document: 1.0 and 0.7 s, 1.9 and
1.7 s, 1.2 and 1.5 s in three runs. These numbers do not show the speed on an office
computer. lawyerlabs/linchpin-ops#104 holds that measurement.

## Defect that this work found

Ctrl+V did nothing in the editor. The editor shell gave the clipboard only pictures. The
correction is lawyerlabs/linchpinDocs#6. The `locks` part fails with an editor bundle from
before that correction. Text from another program is pasted without its formatting.

## Behaviour to know

- Replace All does nothing if one of the matches is in a locked part. The editor says why.
- A lawyer can add a paragraph above the court heading, and paste a copy of a field there. The
  locked originals stay the same.
