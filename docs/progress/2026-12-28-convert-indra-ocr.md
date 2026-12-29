# Convert reads scans with Indra Tiny

All `lawyerlabs/linchpin-libs` crates moved from `e82467c` to
`b26d8333afef42cef23a3d642af2d5d6bbc4638f`, the `main` merge of linchpin-libs
PR #56. It has PRs #54 and #55, which replace the OCR engine as the ADR 0020
amendment decides. The pin and the CLI change are in one PR, because the new
`OcrConfig` does not compile with the old CLI.

What changes for `convert-cli`:

- `--runtime` and `--models` replace `--det`, `--rec` and `--dict`.
  `LINCHPIN_OCR_RUNTIME` and `LINCHPIN_OCR_MODELS` replace the three old
  variables. The old models do not work.
- `--json` has the new field `ocr_engine`. It is null when no text comes from OCR.
- Scanned tables are HTML tables.
- New notes name the pages to check: lines not read, text not clear, two pages in
  one image, and text in columns. Notes count pages from 1; the JSON `index`
  and `page` still count from 0.

`Cargo.lock` loses the `tract` crates and gains `ort`, `ort-sys` and
`libloading` 0.9.1.

Staff still cannot use conversion. The gates of ADR 0020 are open, the release
does not contain the library or the models, and there is no browser workflow.
