# Build plan: local document conversion (ADR 0020)

**Note (2026-12-26):** The CLI is built (`apps/convert-cli`), with local OCR enabled in
the build. Text below that says there is no implementation is history. This note does
not claim that the OCR quality gates passed.

Status: ready for the compatibility spike; no implementation yet. [ADR 0020](../adr/linchpin/0020-local-document-conversion.md) defines the proposed scope: free, offline, single-file PDF/DOCX/image to unredacted Markdown. Start each implementation branch from current `origin/dev` and target `dev`.

**First usable slice:** convert a selectable-text PDF or DOCX from the CLI and get Markdown plus an unredacted warning. A scanned PDF without OCR must produce a clear non-success result. No GUI, embedded-image extraction, standalone image input (arrives with OCR in step 2), structured field extraction, redaction, identifier warnings, batch workflows, or entitlement changes in this build.

## 0. Prove the dependency and OCR paths

Status: done on Linux; Windows unverified. See `docs/progress/doc-convert-ocr-m0-spike.md`.


- Check the exact pinned releases (`pdf_oxide` 0.3.78, `office_oxide` 0.1.17) and the actually resolved feature trees against the Craft licence allowlist before adding dependencies. Record the native-only and OCR-enabled results separately. For OCR, also record each model and dictionary's source, version, redistribution terms and digest. Start with one approved English model set, provisioned as local files; no installer or downloader in this slice.
- After licence clearance, use a standalone spike to build `pdf_oxide` with defaults off and `ocr-tract` only. Verify on Linux and Windows that it accepts explicit local models and produces text and confidence for one synthetic single-image scan without network access. Inspect the resolved feature tree for HTTP clients and native inference runtimes. Keep `ocr`/`ocr-ort` off. Save the commands, feature tree and observed results in a progress fragment.
- **Known pin constraint:** 0.3.78 gates automatic OCR routing on `ocr`, and its direct `ocr_page` processes only the largest embedded image. Do not use the automatic route or claim complete extraction for tiled scans or mixed-content pages using the largest-image helper. Spike an explicit `OcrEngine` path that returns recognized regions and confidence. If full-page rasterization or a version/feature change is needed, record the tradeoff and update the ADR before widening scope. The native CLI can proceed while OCR is blocked.

## 1. Ship native PDF/DOCX through the CLI

**Files:** `doc-convert` crate in `lawyerlabs/linchpin-libs` (its own PR, merged first); then here, root `Cargo.toml` / `Cargo.lock` (git dependency at the merged `rev`) and `apps/convert-cli/`. One conversion entry point owns detection, limits and result semantics; the CLI owns file I/O and presentation. No dependency on Sign or Share app crates.

- Land one vertical test: CLI reads a synthetic PDF, emits Markdown and identifies it as unredacted. Reserve stdout for Markdown and put warnings and diagnostics on stderr. No success status or Markdown artifact for unsupported or failed conversions.
- Add DOCX through the same entry point. Test text order, headings, lists and table shape. Check whether the DOCX library's limit setters are process-wide; if so, use one fixed policy rather than changing them per request. Prove the chosen limits reject excessive expansion rather than returning truncated Markdown as success.
- Cover wrong/unsupported formats, malformed inputs and missing text. Establish input, page and output bounds with boundary tests. Record dropped content; never treat empty output as successful extraction. Use synthetic fixtures with provenance, no document text in logs, and no `unsafe` in first-party code.

**Exit:** both formats work offline from the CLI with documented limits, non-success outcomes, and focused tests. The OCR and MCP gates do not block this slice.

## 2. Add optional offline OCR

**Files:** `doc-convert` in `lawyerlabs/linchpin-libs`, then a `rev` move and `apps/convert-cli/` here; no new service. Use the approved path from step 0. Accept models through operator configuration, not per-input file paths. Leave native text extraction usable with no models installed. Add PNG and JPEG input through the same entry point; an image is always OCR'd.

- Route per page. Use native extraction for text pages and OCR for eligible scan pages, preserving page order. Distinguish a document with separate text and scan pages from a single page containing both; only claim mixed-content coverage where tests prove it. Preserve native text when OCR fails and mark omitted pages or regions explicitly as partial, not complete success. If nothing can be extracted, return typed non-success. Report real OCR confidence when available, not a fabricated value for native or failed pages; label recognized text approximate and unredacted.
- Add bounded decode/inference tests and a release benchmark on the intended minimum Windows hardware (plus Linux). Include clean, skewed, low-contrast, small-print and table scans. Record character error rate, errors in dates and amounts, page latency and peak memory. Run two independent gates: (1) scanned PDFs and (2) standalone images, each with its own corpus and thresholds agreed before using the results. Either can pass alone and enable its input type; if a gate fails, keep that input unavailable and native conversion available. Do not infer a hardware cutoff from a single timing.

**Exit:** a synthetic scan produces checked text with page provenance while offline; missing/bad models, blank pages and unsupported layouts are reported truthfully; quality, resource and licensing gates are recorded.

## 3. Add MCP after admission is settled

**Files:** `apps/convert-cli/` plus a separate reviewed contract change under `linchpin/contracts/shared/mcp/session-admission/` if required. Resolve the missing convert product identifier before publishing any MCP tool. Reuse the shared admission and filesystem boundary patterns, not another app's crate.

- Route the CLI and MCP through the same registered conversion command. Require both automation roots and run admission before protocol startup. Accept input and output only inside their respective roots; fail without producing output on access denial. Test missing roots, denied admission, out-of-root paths and symlink escapes. Preserve the engine's unredacted, approximate, partial and unsupported states in structured results.

**Exit:** one admitted request converts a synthetic file within the roots; denied requests never read or write document data. GUI remains deferred.

## Later: structured extraction (enterprise)

Out of this plan. Firm-hosted in `ee/services/convert` under its own ADR: admin-defined schemas (receipts and invoices first) read from the same OCR output, with staff review before any field is usable. The M0b spike tests whether the layout and table JSON can feed it.

## Verification for implementation PRs

Run focused crate tests first, then the checks in `AGENTS.md` through `scripts/cargo-local.sh`: format, locked workspace Clippy/tests, and the existing Share and Sign WASM checks. Inspect the resolved feature tree with and without OCR and include Windows build and offline smoke evidence for the OCR PR. Append one progress fragment per change. Stop after the applicable exit criteria; do not fold in unrelated features.
