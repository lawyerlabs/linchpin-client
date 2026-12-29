# Convert: the screens for typed files

Staff can use Convert in the browser. It is in the menu directly above Recordings, and on Home. It is off by default.

- `services/app/convert-module` is the browser module. The page and its parts come from the shared functions of the
  staff app, and the catalog shows five Convert screens.
- `crates/pdf-pages` draws PDF pages. It was part of the Sign module. Sign and Convert now use the same code.
- The setting `"convert": true` is now `"convert": {"module_dir": "..."}`. No release had the old form.
- Both images build the module. No release turns Convert on.
- `scripts/test-convert-browser.py` goes from sign-in to download with the real Auth and app programs. It covers a
  complete and an incomplete PDF, a Word file, 200 pages in 28 MB, nine failures, cancel, a lost connection, sign-out,
  a phone and the keyboard.

The owner approved the look on 2026-12-28.

Decision for the operator: the proposed amendment of
[ADR 0027](../adr/linchpin/0027-retained-staff-work.md#amendment-proposed-convert). A merge accepts it.

Not tested: a screen reader, a real phone, Safari and Firefox.

Next: OCR after the gates of ADR 0020.
