# Fixtures

Synthetic, generated in this repo for the M0 / M0b doc-convert OCR spike
(ADR 0020). Not production data.

## Provenance

- **Generator:** `fixtures/make_fixtures.py`, run as
  `python3 fixtures/make_fixtures.py`. Dependencies: Python 3 stdlib +
  Pillow (`PIL`) only. No third-party documents, text or assets.
- **Text:** all names, dates and amounts are invented placeholders
  ("Sample Holdings Inc.", "John Q. Sample", "Lakeshore Legal Services",
  "Corner Mart", "12 March 2026", "$4,250.00", "1113.05"). No real person or
  client data. Invoice and receipt amounts add up (985.00 + 128.05 = 1113.05;
  26.00 + 3.38 = 29.38).
- **Fonts:** DejaVu (fallback Liberation) from
  `/usr/share/fonts/truetype`. Fonts are *rendered into the image*, not
  embedded in the raster outputs. `invoice-text.pdf` uses only Base14
  Helvetica by name (no font file is embedded or redistributed).
- **Output:** written to `fixtures/out/` (gitignored). Regenerate with the
  script; results are deterministic apart from JPEG compression.

## Files

| File | What it is |
|---|---|
| `out/scan.png` | rendered synthetic legal-style page, ~300 dpi (2550×3300 px) |
| `out/scan.pdf` | one page embedding `scan.png` (Pillow PDF writer) |
| `out/tiled.pdf` | one page; the same text split across TWO separate JPEG XObjects (top half / bottom half). Hand-written minimal PDF with a correct `xref`. Used to show that `pdf_oxide::ocr::ocr_page` (largest-image helper) misses part of the page |
| `out/expected.txt` | ground-truth text of the rendered lines (M0) |
| `out/invoice.png` | rendered synthetic invoice, ~300 dpi (2550×3300 px): firm header, invoice no / date / due / bill-to, a 5×4 line-item table, Subtotal/HST/Total |
| `out/invoice-scan.pdf` | one page embedding `invoice.png` (Pillow PDF writer) — image-only, no text layer |
| `out/invoice-text.pdf` | the SAME invoice as a REAL text layer: hand-written minimal PDF with a correct `xref`, Base14 Helvetica via `Tf`/`Tm`/`Tj`, same layout scaled to 612×792 pt |
| `out/receipt.jpg` | rendered synthetic narrow receipt (JPEG, 1200×1150 px): store name, datetime, 4 item rows, Subtotal/Tax/Total, payment line |
| `out/receipt-scan.pdf` | one page embedding `receipt.jpg` (Pillow PDF writer, 200 dpi) |
| `out/invoice.expected.json`, `out/receipt.expected.json` | ground truth `{kv, amounts, dates, table}` for scoring |
| `score.py` | scores `out/*.json` (from `ocr-spike json`) against the expected files; prints one markdown table. Run `python3 fixtures/score.py` |
