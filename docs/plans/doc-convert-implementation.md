# Doc-convert implementation plan (ADR 0020)

Status: plan only. ADR 0020 is amended to include local OCR via
`pdf_oxide`'s `ocr-tract` feature (pure-Rust `tract-onnx` backend, local
model files only, no network). Nothing is implemented yet.

Branch: `feat/doc-convert-ocr` off `feat/doc-convert` (PR #32).
Integration branch: `prepare/linchpin-client`.

## Gates before any code

1. **Licence gate (rule 26).** Verify `tract-onnx`, `ndarray` and the OCR
   model weights + dictionary files (PaddleOCR family, Apache-2.0) against
   `standards/licences.md`; record model provenance (source, version,
   checksum) in the crate. Do not ship models until this is done.
2. **MCP admission contract.** The `product` enum has no convert product;
   decide the mapping (contract change or alias) before MCP ships.
3. **Host app decision.** `apps/convert-cli` (new) vs. an existing CLI.
   Default: new `apps/convert-cli`, depending only on `crates/doc-convert`.

## Phase 1 — engine crate (`crates/doc-convert`)

- Crate skeleton under root MIT/Apache licence, `unsafe` forbidden,
  `scripts/cargo-local.sh` for builds.
- `pdf_oxide` pinned `0.3.78`, `default-features = false`, features
  `["ocr-tract"]` only. `office_oxide` pinned `0.1.17`, with
  `limits::set_max_text_chars` / `set_max_memory_bytes` set before reading.
- One public entry point: convert a single file → typed result
  (`Ok` / `Unsupported` / `Error`), carrying provenance
  (`NativeText` / `Ocr` / `Fallback`), per-page confidence, the
  `unredacted` label, and dropped-content notes.
- PDF routing: native extraction where a text layer exists; per-page
  `needs_ocr` / `extract_text_with_ocr` for scanned, image-text and mixed
  pages. OCR-to-nothing or missing models → `Fallback` / `Unsupported`,
  never an empty success, never mislabelled `Ocr`.
- OCR models are local files only (path via config / `$PDF_OXIDE_MODEL_DIR`);
  no download code, no `ureq`. Model absence reports `unavailable` truthfully.
- DOCX: headings, paragraphs, lists, tables; limit breach is an error
  before full expansion.
- CPU floor: below it, OCR reports `unavailable` (threshold decided in
  Phase 3 benchmarking); native extraction still works.
- Synthetic fixtures only, with provenance recorded. Hostile-input sweep
  joins the crate's tests (malformed/truncated inputs must error, not panic).

## Phase 2 — surfaces

- One registered convert command; app, CLI and MCP all call it.
- `apps/convert-cli`: CLI + MCP. MCP refuses to start without
  `--automation-read-root` and `--automation-write-root`, refuses paths
  outside them, runs session admission before the protocol loop.
- GUI deferred; thin GUI later, on the same command.

## Phase 3 — OCR quality gate

- Benchmark on synthetic scanned fixtures (clean scan, low-contrast,
  skewed, dense table): character accuracy, page time on the CPU floor,
  model size. Decide ship/no-ship for OCR and the `unavailable` threshold.
- If accuracy is unacceptable for legal text, OCR ships as
  `unavailable` by default and native extraction remains the v1 story;
  the ADR stays honest either way.
- Model provisioning: user-initiated download, cached locally, following
  the Capture STT pattern. Never automatic, never at conversion time.

## Phase 4 — hardening

- Identifier warning (optional, counts only, never masks) — decide ship.
- Limit values (`set_max_text_chars`, `set_max_memory_bytes`) from
  fixture measurements.
- Licence scan of the full dependency tree (all targets, incl. `r-efi`).

## Acceptance (from ADR 0020)

- Text PDF → Markdown contains known body phrases in source order;
  larger heading text becomes a Markdown heading, body text does not.
- Image-only PDF with models → OCR'd Markdown with `Ocr` provenance and
  confidence; without models → `unsupported`, not empty success.
- Mixed PDF → native text pages native, scanned pages OCR'd only.
- DOCX with heading styles, bulleted/numbered lists and a table →
  headings, list items, Markdown table with the same row/column count.
- Limit breach rejected with an error before full expansion.
- Malformed/truncated inputs error without panic; in hostile-input sweep.
- CLI and MCP results include the `unredacted` label; MCP refuses
  missing roots and out-of-root paths.
- Dependency tree contains no network client; crate has no `unsafe`.

## Checks (per AGENTS.md)

`cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked` (via `scripts/cargo-local.sh`).

## Effort estimate

One developer: Phase 1 ≈ 1–2 weeks, Phase 2 ≈ 1 week, Phase 3 ≈ 3–5 days
(plus model provisioning), Phase 4 ≈ 2–3 days. The licence gate and the
admission-contract decision are the main schedule risks, not the code.
