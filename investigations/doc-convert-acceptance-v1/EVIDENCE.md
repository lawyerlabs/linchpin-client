# doc-convert v1 acceptance run (ADR 0020)

Run 2026-12-20 through `convert-cli` built from `dev` at `7150db7`, which pins
`lawyerlabs/linchpin-libs` `ff74a16623151019307b189576c1cb3162036f2d`. Linux
only. OCR models (`monkt-ppocr-en`), supplied locally, SHA-256:

```
ee40e80071ba3a320d4efda75f3e22047a7d049e9bf7bcaaf9daea23fc21b935  ch_PP-OCRv3_det.onnx
4e16deb22c4da6468bdca539b2cd3c8687825538b67109177c47d359ab994cd7  en_PP-OCRv5_mobile_rec.onnx
e025a66d31f327ba0c232e03f407ae8d105e1e709e7ccb3f408aa778c24e70d6  en_PP-OCRv5_dict.txt
```

## Result

7 of 9 checks pass. 1 check passes with a defect in the JSON layout. 1 check
passes for the CLI only, because MCP is not built.

| # | ADR 0020 check | Result | Evidence |
|---|---|---|---|
| 1 | Text PDF: body phrases in source order | Pass | Case 1 |
| 2 | Larger heading text becomes a Markdown heading; body does not | Pass | Case 1: `# Sample Agreement`, body lines plain |
| 3 | Image-only PDF: OCR with models gives `Ocr` provenance and confidence; no models gives a plain unsupported reason | Pass, with defect A | Cases 3a–3c: provenance `ocr`, page confidence 0.987; without `--ocr` exit 1 "PDF has no extractable text layer (scanned pages need OCR)"; `--ocr` without models exit 1 "OCR detection model path is not set" |
| 4 | PNG and JPEG: OCR with models; unsupported without | Pass, with finding B | Cases 4a–4c: all 8 invoice lines, page confidence 0.992 |
| 5 | Truthful provenance: empty OCR page is `Fallback`; mixed PDF uses native text for text pages | Pass | Case 5b: page 0 `native_text`, page 1 `ocr`. Case 5a2: page 0 `fallback` with note "page produced no OCR text", page 1 `ocr`. All-blank scan: exit 1, no empty success |
| 6 | DOCX headings, bulleted and numbered lists, table with same rows and columns | Pass | Case 6: 2×3 table kept |
| 7 | DOCX over a limit is rejected before full expansion | Pass, with finding C | Case 7: exit 1, "decompression limit exceeded … more than 2097152 bytes" |
| 8 | Malformed or truncated file errors without a panic | Pass | Cases 8a–8c: exit 1 with a reason |
| 9 | CLI and MCP results carry the `unredacted` label | CLI pass; MCP not built | Every success prints "note: output is unredacted document text"; JSON has `"unredacted": true` |

No run printed text to stdout on failure. No run panicked.

## Defects and findings

**A. Defect: OCR region boxes on PDF pages are far outside the page.** On the
612×792 pt scanned page, region boxes have `x` near 17,000 and `y` up to
311,507. Box width and height are plausible. `page_bbox` in
`crates/doc-convert/src/ocr.rs` applies the image matrix to pixel coordinates
and then scales again by page size over pixel size, so the position is scaled
twice. The image's y axis (top down) is also not flipped into PDF user space
(bottom up), which native-text regions use. PNG and JPEG input is not affected:
its boxes are in pixels and look correct. Markdown text is not affected. Fix it
in `linchpin-libs` before anything consumes OCR geometry.

*Fix:* `linchpin-libs` PR #6, released to `main` at `51e2b0f` (PR #7). It
normalises pixels to the image's unit square, flips the row, and applies the
image matrix once. `linchpin-client` PR #82 moves the pin. Check 3 re-run with
the PR #82 build (OCR boxes, PDF user space):

| Fixture (media box) | Top line | Bottom line | Max x+w / y+h |
|---|---|---|---|
| `scan.pdf` (595.2×841.92) | SAMPLE AGREEMENT y=793.6 | Signed y=456.8 | 477.0 / 808.7 |
| `tiled.pdf` (1240×1754) | SAMPLE AGREEMENT y=1656.4 | Signed y=955.0 | 994.2 / 1685.0 |
| `mixed.pdf` p1 (612×792) | INVOICE y=746.7 | Total 169.50 y=514.2 | 238.8 / 760.5 |

Every box is inside its media box, and top lines have the larger `y`.

**B. Finding: misleading message for an image without `--ocr`.** `convert-cli
invoice.png` says "image input requires OCR, which is not available in this
build". This build has OCR; the user did not pass `--ocr`. The CLI should say to
pass `--ocr` with model paths.

**C. Finding: limit errors are reported as engine errors.** The oversize DOCX
fails as `conversion engine error`, not as a limit error. The result is
correct; the error category is not. ADR 0020 decision 5 names the global
`set_max_*` functions; the crate uses per-document `ParseOptions` limits
instead, which gives the same protection without changing other conversions.

**D. Observation: OCR Markdown is one paragraph.** Recognised lines are joined
with spaces, with no line breaks or headings. Text and order are correct. ADR
0020 decision 4 allows heading inference from OCR geometry "where the data
allows"; it is not done.

**E. Observation: one OCR character error.** On the two-tile page, `$4,250.00`
was read as `$4.250.00`. The single-image page read it correctly. This is the
expected class of error that the "approximate" label covers.

Not covered here: Windows run-time OCR, real (non-synthetic) scans, MCP.

## Reproduce

1. In a scratch directory, copy `text.pdf`, `empty.pdf`, `doc.docx`,
   `oversize.docx` and `make_ocr_fixtures.py` from
   `linchpin-libs` `crates/doc-convert/tests/fixtures/` at the pinned rev.
2. Run `python3 make_ocr_fixtures.py`, then
   `python3 <this folder>/make_extra_fixtures.py` from the scratch directory
   (copy the script in first; it writes to `out/`). Requires Pillow.
3. Build: `cargo build -p linchpin-convert-cli --locked --offline`.
4. Run: `FIXTURES=<scratch directory> ./run.sh`. The script expects the
   binary under `$HOME/.cache/linchpin-apps/target/debug/` and the models under
   `$HOME/.cache/linchpin-apps/ocr-models/monkt-ppocr-en/`.

Fixture SHA-256 from this run. `out/scan.pdf` changes on every build because
Pillow writes the current time into `/CreationDate`; the other fixtures repeat
exactly. A second run from these scripts in a clean directory gave the same
exit codes, provenance and notes for every case.

```
071d10ce2e98eba6e365cc8ce25dd7617f9f26c6c764c53dcab63563e9cfdb13  text.pdf
a74d67f231b4898adc11fb01f1f63fa140b46841bb2635c925bee52e57dffd25  empty.pdf
35d04af56b24ff39215c6d0d61c6b00e4e1b89cde2693e49ac159c43cd719d1d  doc.docx
e3381e01990b896277402cef4b0843ffbcb5789b7239639b67e93e6f78a6d46d  oversize.docx
92df60beeb63dd492ee310528dd3706b717bd6e991e89b508fd02a91aac85e7b  out/scan.pdf
79709b474799197ef25f2ef5f9712de794380eb342581e0732a9f5bfddad533d  out/tiled.pdf
8e9c5d361a0a28edea76e59dffac9dc80c51fc11a94ac8e399519b697dcbf73a  out/invoice.png
e5e982a56352f72de34ae0f159055222299967509a931581ee95a2a8b4d9664a  out/invoice.jpg
7add746adeeb4e61df65414f5f321b25b24066b2cb9447c161a4fe9d964f7c46  out/blank.pdf
1b1caac4bb25e1044c4f98232fcac7caceead6b141a6eb7568a3c72641052211  out/mixed.pdf
b47159530742110e911873200dcf67a5110ab7b52696203711aefb4ad9078a64  out/blank-plus-scan.pdf
f2dec997d9277115dfba1fea5b7d792ccf3c6f31f56032e0a1a4b76136cfbc99  out/truncated.pdf
531f87fa5a7e6e0d8e9b1934f45050c00dec12a5a0b7fb91b9db832e58dcfb5d  out/truncated.docx
```
