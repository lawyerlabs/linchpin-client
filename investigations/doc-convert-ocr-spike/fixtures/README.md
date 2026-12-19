# Fixtures

Synthetic, generated in this repo for the M0 doc-convert OCR spike
(ADR 0020). Not production data.

## Provenance

- **Generator:** `fixtures/make_fixtures.py`, run as
  `python3 fixtures/make_fixtures.py`. Dependencies: Python 3 stdlib +
  Pillow (`PIL`) only. No third-party documents, text or assets.
- **Text:** all names, dates and amounts are invented placeholders
  ("Sample Holdings Inc.", "John Q. Sample", "12 March 2026",
  "$4,250.00"). No real person or client data.
- **Fonts:** DejaVu (fallback Liberation) from
  `/usr/share/fonts/truetype`. Fonts are *rendered into the image*, not
  embedded in the output files, so no font file is redistributed.
- **Output:** written to `fixtures/out/` (gitignored). Regenerate with the
  script; results are deterministic apart from JPEG compression of the
  tiled scan.

## Files

| File | What it is |
|---|---|
| `out/scan.png` | rendered synthetic legal-style page, ~300 dpi (2550×3300 px) |
| `out/scan.pdf` | one page embedding `scan.png` (Pillow PDF writer) |
| `out/tiled.pdf` | one page; the same text split across TWO separate JPEG XObjects (top half / bottom half). Hand-written minimal PDF with a correct `xref`. Used to show that `pdf_oxide::ocr::ocr_page` (largest-image helper) misses part of the page |
| `out/expected.txt` | ground-truth text of the rendered lines |
