# EVIDENCE — doc-convert OCR M0 spike

Standalone spike (ADR 0020 / `docs/plans/doc-convert-implementation.md`, section
"0. Prove the dependency and OCR paths"). Not production code. It proves that
`pdf_oxide =0.3.78` with the pure-Rust `ocr-tract` feature accepts **explicit
local** OCR models and produces text + confidence **offline**, with no native
inference runtime.

Crate is *not* a workspace member: it carries its own `Cargo.toml`/`Cargo.lock`
and is listed in the root workspace `[workspace] exclude`.

Fixture-generator provenance: `fixtures/README.md`. All fixtures are synthetic
(our own work).

## 1. Model set

Reference by name + SHA-256 only; **not** copied into the repo. Located and read
from outside the tree at `~/.cache/linchpin-apps/ocr-models/monkt-ppocr-en/`
(pinned upstream provenance in that directory's own `PROVENANCE.md`).

| File | Role | SHA-256 |
|---|---|---|
| `monkt-ppocr-en/ch_PP-OCRv3_det.onnx` | DBNet detection | `ee40e80071ba3a320d4efda75f3e22047a7d049e9bf7bcaaf9daea23fc21b935` |
| `monkt-ppocr-en/en_PP-OCRv5_mobile_rec.onnx` | recognition | `4e16deb22c4da6468bdca539b2cd3c8687825538b67109177c47d359ab994cd7` |
| `monkt-ppocr-en/en_PP-OCRv5_dict.txt` | dictionary (used as-is) | `e025a66d31f327ba0c232e03f407ae8d105e1e709e7ccb3f408aa778c24e70d6` |

Passed straight to `OcrEngine::new(det, rec, dict, OcrConfig::default())`.
`OcrConfig::default()` sets no model paths, and the `ocr-tract` backend has no
bundled-model or download path — the only inputs are these explicit files.

## 2. End-to-end run (network disabled)

Every run below was executed inside `unshare -rn` (new network + user namespace,
no interfaces), so any network access would fail. Wall time, CPU and peak RSS
from `/usr/bin/time -v`.

Release binary: `$HOME/.cache/linchpin-apps/target-doc-convert-ocr-spike/release/ocr-spike`
(`CARGO_TARGET_DIR` override; never `/tmp`).

```
M=$HOME/.cache/linchpin-apps/ocr-models/monkt-ppocr-en
BIN=$HOME/.cache/linchpin-apps/target-doc-convert-ocr-spike/release/ocr-spike

unshare -rn /usr/bin/time -v $BIN image "$M/ch_PP-OCRv3_det.onnx" \
  "$M/en_PP-OCRv5_mobile_rec.onnx" "$M/en_PP-OCRv5_dict.txt" fixtures/out/scan.png
unshare -rn /usr/bin/time -v $BIN pdf   "$M/ch_PP-OCRv3_det.onnx" \
  "$M/en_PP-OCRv5_mobile_rec.onnx" "$M/en_PP-OCRv5_dict.txt" fixtures/out/scan.pdf
unshare -rn /usr/bin/time -v $BIN pdf   "$M/ch_PP-OCRv3_det.onnx" \
  "$M/en_PP-OCRv5_mobile_rec.onnx" "$M/en_PP-OCRv5_dict.txt" fixtures/out/tiled.pdf
```

Raw captures: `evidence/run-*.stdout.txt`, `evidence/run-*.stderr.txt`.

### Summary

| Fixture | Route | spans | conf min / mean | OCR ms | wall | peak RSS | difflib vs `expected.txt` |
|---|---|---|---|---|---|---|---|
| `scan.png` | `ocr_image` | 7 | 0.9682 / 0.9844 | 3977 | 4.05 s | 191.6 MiB | 0.9519 |
| `scan.pdf` | explicit per-image | 7 | 0.9571 / 0.9873 | 3464 | 8.25 s | 261.5 MiB | 0.9519 |
| `tiled.pdf` | explicit per-image | 7 + 0 | 0.9590 / 0.9866 | 3005 + 829 | 5.52 s | 229.5 MiB | 0.9520 |

`elapsed_ms` is the binary's own timing around the OCR call(s) only; `wall` is
the whole process (model load + parse + OCR). difflib is a
`SequenceMatcher(None, expected, ocr).ratio()` on whitespace-normalised strings.
The residual ~0.05 differs only in: dropped trailing `.` after `Inc.`,
`Toronto.`, `firm.`; the underscore rule `_______` in the `Signed:` line not
emitted. One case-flip: `March` read as `MarCh` in `tiled.pdf`.

### `scan.png` (image subcommand)

stdout (reading order):

```
AGREEMENT dated 12 March 2026 THIS AGREEMENT is made between Sample Holdings Inc and John Q. Sample, of the City of Toronto 1. The Client shall pay $4,250.00 on or before 30 April 2026, by cheque payable to the firm Signed: A. Example, Barrister & Solicitor
```

stderr: `spans=7 conf_min=0.9682 conf_mean=0.9844 total_conf=0.9844 elapsed_ms=3977`.

### `scan.pdf` (pdf subcommand)

```
pages=1
=== page 0: type=ScannedPage needs_ocr=true images=1
--- explicit image[0] 2550x3300 text: <same text as above>
--- ocr_page(largest-image helper) text: <same text>
--- ocr::extract_text_with_ocr text: <same text>
```
`native text chars=0`. `detect_page_type` → `ScannedPage`, `needs_ocr=true`. All
three routes agree; the explicit per-image loop, the largest-image helper
(`ocr_page`), and `ocr::extract_text_with_ocr` each read the single embedded
image.

### `tiled.pdf` — the largest-image limitation

Fixture: one page, **two** equal-area embedded JPEG (DCTDecode) XObjects,
`2550×1650` each (`/Im1` top at `y=h2`, `/Im2` bottom at `y=0`). In this fixture
the page text lies entirely in the top tile.

```
pages=1
=== page 0: type=ScannedPage needs_ocr=true images=2
  image sizes: ["2550x1650", "2550x1650"]
--- explicit image[0] 2550x1650 text: AGREEMENT dated 12 MarCh 2026 THIS AGREEMENT is made between Sample Holdings Inc. and John Q. Sample, of the City of Toronto 1. The Client shall pay $4,250.00 on or before 30 April 2026, by cheque payable to the firm. Signed: A. Example, Barrister & Solicitor
--- explicit image[1] 2550x1650 text:
--- ocr_page(largest-image helper) text:
--- ocr::extract_text_with_ocr text:
```

- explicit `image[0]` (top tile): 7 spans, conf_min 0.9590, conf_mean 0.9866, 3005 ms.
- explicit `image[1]` (bottom tile): 0 spans, 829 ms.
- `ocr_page` and `ocr::extract_text_with_ocr`: **empty string**.

Root cause (pdf_oxide 0.3.78 `src/ocr/mod.rs`): both helpers pick a single
embedded image with `images.iter().max_by_key(|img| w*h)` (`ocr_page`
lines 235–238, `ocr_page_spans` lines 281–284). The two tiles have equal area,
and Rust's `max_by_key` returns the **last** maximum on a tie, so it selects the
blank bottom tile. The explicit per-image loop (this spike's `pdf` path) is the
only route that reads every embedded image.

Consequence for the plan: `ocr_page` / `extract_text_with_ocr` are safe only
when a page really has one dominant scan. On multi-image / tiled pages they can
return nothing (here) or silently miss tiles. Any doc-convert design must drive
OCR per embedded image, not via the largest-image helper.

## 3. Dependency evidence (no native runtime, no network)

`cargo tree -e normal,build --target all` → `evidence/tree-all.txt` (576 lines).
`cargo tree -e features -i pdf_oxide` → `evidence/tree-features-pdf_oxide.txt`.

`pdf_oxide` is built with exactly one feature, `ocr-tract`:

```
pdf_oxide v0.3.78
└── pdf_oxide feature "ocr-tract"
    └── doc-convert-ocr-spike v0.0.0
        └── doc-convert-ocr-spike feature "default" (command-line)
```

From pdf_oxide's manifest, `ocr-tract = ["dep:tract-onnx", "dep:ndarray"]`,
whereas the native/list variants are gated on other features (`ocr =
["dep:ort","dep:ndarray","dep:ureq"]`, `gpu = ["dep:ort","ml"]`) and are **off**.

Forbidden-crate grep over the resolved tree
(`ureq|reqwest|hyper|ort|onnxruntime|openssl|native-tls|curl|tokio`): **no
matches**. Inference is pure Rust `tract-onnx 0.22.7` (+ `tract-core/hir/linalg/
data/nnef/onnx-opl`, `ndarray 0.17.2`). Extra non-OCR normal dep pulled by
pdf_oxide itself: `office_oxide 0.1.17`.

## 4. Licence scan

`cargo metadata --format-version 1` evaluated against the rule-26 allowlist →
`evidence/licenses.txt`. (The raw metadata JSON is regenerable with that one
command and is not kept.)

**266 packages; 1 not on the allowlist** — `doc-convert-ocr-spike 0.0.0: ''`,
i.e. this `publish = false` spike crate has no licence field. Every third-party
dependency (including the whole `tract`/`ndarray` OCR path) is covered by the
allowlist (MIT / Apache-2.0 / BSD / Zlib / Unlicense / Unicode-3.0 /
`Apache-2.0 WITH LLVM-exception` / …).

## 5. Linux build + binary size

`cargo build --release` succeeds on `x86_64-unknown-linux-gnu`.

```
-rwxrwxr-x 35831624  .../target-doc-convert-ocr-spike/release/ocr-spike
```

Binary size: **35 831 624 bytes ≈ 34.2 MiB**.

## 6. Windows cross-check — NOT VERIFIED

`cargo check --release --target x86_64-pc-windows-msvc`
(`evidence/check-windows-msvc.txt`) and `-gnu`
(`evidence/check-windows-gnu.txt`) **both fail in a C/asm build script, not in
Rust code**:

- msvc: `cc-rs` assembles `psm`'s `src/arch/x86_64_windows_gnu.s` with the host
  assembler → `unknown pseudo-op: .def` (needs MSVC build tools).
- gnu: `failed to find tool "x86_64-w64-mingw32-gcc"` (mingw not installed).

`psm 0.1.32` is a normal dep of `pest_stack_guard → pest → liquid-core → liquid
→ tract-nnef` (transitive via the OCR path). The failure is the missing cross C
toolchain on this host, so the failure stops **before** the spike's own crate is
type-checked. Windows compatibility is therefore unverified — needs a host with
the MSVC or mingw-w64 toolchain, or a Windows runner. Runtime on Windows is also
not exercised here.

## 7. Acceptance

- Linux release build: **PASS**.
- Offline OCR, explicit models, three fixtures: **PASS** (see §2).
- Dependency/network/native-runtime constraints: **PASS** (§3).
- Licence allowlist: **PASS** except the unlicensed spike crate itself (§4).
- Windows check: **NOT VERIFIED** — host toolchain gap (§6).
- Root workspace still excludes the spike (own lockfile, own `[workspace]`).

## M0b — structured JSON: receipts and invoices

New `json` subcommand emits one schema for every input type (serde/serde_json
added to the spike crate):

```
{ source_file,
  pages: [ { index, width, height,
             regions: [ { kind, text, bbox, provenance, confidence? } ],
             tables:  [ { bbox?, rows: [[cell,...]], provenance } ] } ] }
```

Routes: text-PDF page → `extract_structured` + `extract_tables`
(`provenance: native_text`); scanned-PDF page → OCR every embedded image and
map image pixels to page points through the image CTM (`ocr`); image file →
OCR, page space is image pixels (`ocr`).

New synthetic fixtures (all invented; `fixtures/README.md`):
`invoice.png` + `invoice-scan.pdf` (image only), `invoice-text.pdf` (same
content as a **real text layer**: hand-written PDF, Base14 Helvetica,
`Tm`/`Tj`, correct `xref`), `receipt.jpg` + `receipt-scan.pdf`, and ground
truth `invoice.expected.json` / `receipt.expected.json` shaped
`{kv, amounts, dates, table}`.

### Commands

```
M=$HOME/.cache/linchpin-apps/ocr-models/monkt-ppocr-en
BIN=$HOME/.cache/linchpin-apps/target-doc-convert-ocr-spike/release/ocr-spike

unshare -rn $BIN json "$M/ch_PP-OCRv3_det.onnx" "$M/en_PP-OCRv5_mobile_rec.onnx" \
  "$M/en_PP-OCRv5_dict.txt" <file> > fixtures/out/<stem>.json
# run for invoice-text.pdf, invoice-scan.pdf, invoice.png, receipt.jpg,
# receipt-scan.pdf; then:
python3 fixtures/score.py
```

`fixtures/score.py` pairs each `out/*.json` with the expected file whose stem
is the part before the first `-`, and scores kv/amounts/dates as verbatim
substring matches in the joined region text.

### Sample JSON (trimmed)

`invoice-text.pdf` — native text route; note the table grid keeps only
Qty/Unit price/Amount and folds the totals in:

```json
{ "source_file": "fixtures/out/invoice-text.pdf",
  "pages": [ { "index": 0, "width": 612.0, "height": 792.0,
    "regions": [
      { "kind": "BodyBlock", "text": "Lakeshore Legal Services Invoice No: INV-2026-0042 …",
        "bbox": {"x": 48.0, "y": 505.44, "width": 281.60352, "height": 238.56},
        "provenance": "native_text" },
      { "kind": "BodyBlock", "text": "Unit price Amount 150.00 300.00 …",
        "bbox": {"x": 384.0, "y": 439.68, "width": 137.6333, "height": 165.12},
        "provenance": "native_text" },
      { "kind": "MarginalLabel", "text": "2 3 1 5",
        "bbox": {"x": 312.0, "y": 505.44, "width": 5.8713684, "height": 75.359985},
        "provenance": "native_text" } ],
    "tables": [ { "bbox": {"x": 312.0, "y": 439.68, "width": 209.6333, "height": 165.12},
      "rows": [
        ["Qty", "Unit price", "Amount"],
        ["2", "150.00", "300.00"],
        ["3", "75.00", "225.00"],
        ["…", "…", "…"],
        ["", "Subtotal", "985.00"],
        ["", "HST 13%", "128.05"],
        ["", "Total", "1113.05"] ],
      "provenance": "native_text" } ] } ] }
```

`invoice-scan.pdf` — OCR route; spans placed in page points, no table:

```json
{ "source_file": "fixtures/out/invoice-scan.pdf",
  "pages": [ { "index": 0, "width": 612.0, "height": 792.0,
    "regions": [
      { "kind": "TextLine", "text": "HST 13%",
        "bbox": {"x": 383.57767, "y": 459.47766, "width": 52.06967, "height": 11.644623},
        "provenance": "ocr", "confidence": 0.9998 },
      "… 31 TextLine regions in total …" ],
    "tables": [] } ] }
```

### Score

```
| Fixture | kv | amounts | dates | table | dims got/exp | cells |
|---|---|---|---|---|---|---|
| invoice-png.json | 100% | 100% | 100% | n | 0x0/5x4 | -- |
| invoice-scan.json | 100% | 100% | 100% | n | 0x0/5x4 | -- |
| invoice-text.json | 100% | 100% | 100% | y | 8x3/5x4 | n/a |
| receipt-jpg.json | 100% | 100% | 100% | y | 10x4/4x2 | n/a |
| receipt-scan.json | 100% | 100% | 100% | y | 10x4/4x2 | n/a |
```

Every expected kv value, amount and date appears verbatim in the joined region
text on all five fixtures — via native regions on `invoice-text.pdf`, via OCR
spans on the other four. Table structure is where both routes fall short.

### Native `extract_tables` on `invoice-text.pdf` — works, wrong columns

It does detect a grid (bbox x=312..521.6, 8 rows × 3 cols) and the cells it
keeps are verbatim, but the columns are wrong against the visual 5×4 table:

- the **Description column is dropped** — item names never enter the grid;
  they surface as separate `BodyBlock` / `MarginalLabel` regions
  ("Unit price Amount 150.00 300.00 …", "2 3 1 5");
- Qty / Unit price / Amount are kept;
- the Subtotal / HST / Total rows fold into the grid (3 extra rows).

Cell exact-match is not computed because dimensions do not match expected.

### `detect_tables_from_spans` on OCR line-level spans — partial

- `invoice-scan.pdf` and `invoice.png`: **0 tables**, even though the 31
  spans are correctly placed. The default config finds no table in these
  column-aligned line spans.
- `receipt-scan.pdf` / `receipt.jpg`: one **over-merged 10×4 grid** (expected
  4×2 items table): store name and datetime header rows, the 4 item rows,
  Subtotal/Tax/Total and the Payment row all fold into a single grid.
  Item names land in column 0, right-aligned prices in column 3, and columns
  1–2 are empty — the merge happens where a right-aligned price column meets
  empty spacer columns, and header/total lines are not separated from items.
  Decimal points are dropped inside cells: `"29.38"` → `"29 38"`,
  `"3.38"` → `"3 38"`.
- Table bboxes are not trustworthy even when rows are: `receipt-scan`'s
  mapped bbox is y=-325.4, 723×699, hanging off the 432×414-point page;
  `receipt-jpg`'s is 2009 wide on a 1200-px image. Region bboxes on the same
  outputs are placed correctly in-page.

### Placement

OCR bounding rects are mapped from image-pixel space to page space through
the image's CTM (`matrix()`/`bbox()` from pdf_oxide). `invoice-scan.pdf` and
M0's `scan.pdf` yield 612×792-point pages (US Letter); the receipt fixture
embedded at 200 dpi yields 432×414 points. The image route keeps raw pixel
space: `invoice.png` = 2550×3300, `receipt.jpg` = 1200×1150. Every CTM-mapped
region bbox falls inside its page's MediaBox.

### Takeaway for the plan

Text plus amounts/dates are reliable from both the native and OCR routes.
Table structure is not: native extraction drops columns from a clean text
invoice, and OCR span detection either finds nothing (invoice) or returns an
over-merged grid with mangled cells (receipt). A doc-convert design that needs
true tables must infer columns/rows itself (e.g. clustering span x positions)
rather than rely on either pdf_oxide default.
