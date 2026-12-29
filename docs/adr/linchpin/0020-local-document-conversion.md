# ADR 0020: Free local document conversion to Markdown

**Status:** Proposed. The CLI is built (`apps/convert-cli`). Convert has no MCP
entry point.

**Date:** 2026-12-18

**Amended (proposed):** 2026-12-28 — [OCR engine](#amendment-ocr-engine-2026-12-28)

## Context

Firm staff want to turn a PDF or DOCX into Markdown they can read, search or paste into other tools. Today no app in this workspace does this.

The owner decided on 2026-12-18 that single-file conversion is a free, open, local feature. It needs no entitlement. Batch work, watched folders and job history are enterprise features for a later, separate service.

Relevant constraints:

- Reusable parsers SHOULD live in a shared library repository (AGENTS.md rule 9). For Linchpin-owned code that is `lawyerlabs/linchpin-libs` (`MIT OR Apache-2.0`, no app policy, no `ee/` code, no dependency on Sign, Share or Setup crates), pinned at one merged `rev`.
- Apps are Rust only (rule 11). Engine changes go through registered commands, and every feature works without the GUI (rule 14).
- Unsupported behaviour is reported truthfully, never as success (rule 15).
- MCP entry points refuse to start without automation roots and refuse file access outside them (rule 18). The draft [MCP session admission contract](../../../linchpin/contracts/shared/mcp/session-admission/README.md) ([ADR 0010](0010-mcp-session-admission.md)) adds a fail-closed admission check before the protocol loop.
- Clean room (rule 23) and the dependency licence list (rule 26) apply.
- [ADR 0004](0004-shared-ai-workflow-api.md) and [ADR 0006](0006-word-assistant-policy.md) forbid whole-document uploads, defer automated redaction, and forbid calling text "anonymized".
- `craft-pdf` from storytold/craft-libs is already a workspace dependency (features `["raster"]`), used by `apps/sign`. It exposes no text-extraction API, so it cannot do this job.

  **Note (2026-12-26):** `apps/sign` is removed ([ADR 0028](0028-browser-only-staff-app.md)).

## Decision

1. **Scope.** Convert one PDF, DOCX or image file (PNG, JPEG) to Markdown, on the device, with no network access. Images are always OCR'd. Free and open. No entitlement check.
2. **Location.** The engine is a `doc-convert` crate in `lawyerlabs/linchpin-libs` under `MIT OR Apache-2.0`, not in this repository and not under `ee/`. It holds format handling, limits and result semantics only; no app policy. This repository consumes it as a git dependency at one `rev` merged on `linchpin-libs` `main`, and each `rev` move is its own PR. `apps/convert-cli` and the future `ee/services/convert` stay here.
3. **No network.** The `doc-convert` crate makes no network calls and depends on no network crate. It never sends a document or page image anywhere, including for OCR. OCR models are supplied as local files and are never fetched at runtime; the `ocr` feature's `ureq` download path is not used.
4. **PDF.** Use `pdf_oxide` (pinned `0.3.78`, `default-features = false`, features `ocr-tract`) for text extraction, Markdown conversion and local OCR. Its `ocr`, `ml`, `rendering`, `signatures` and `python` features are off. `ocr-tract` runs the DBNet++ detection and SVTR recognition models through the pure-Rust `tract-onnx` backend — no C++ runtime, no `ort`, no network. Infer headings from font size where the extracted data allows, including from OCR geometry. Pages with a text layer are extracted natively; pages classified as scanned, image-text or mixed are OCR'd by running `OcrEngine::ocr_image` on every embedded image of the page. The library helpers `ocr_page` and `extract_text_with_ocr` OCR only the largest image and are not used (M0 spike, `docs/progress/doc-convert-ocr-m0-spike.md`). Standalone images use the same engine call. A page that OCRs to nothing, or where OCR models are missing, falls back to native extraction with a precise reason — never labelled `Ocr` and never an empty success. Results carry the provenance (`NativeText` / `Ocr` / `Fallback`) and per-page confidence. Never remote OCR.
5. **DOCX.** Use `office_oxide` (pinned `0.1.17`) for DOCX-to-Markdown conversion: headings, paragraphs, lists and tables. The crate's resource budget is a default of 256 Mi characters; that default did not stop an 85 KB fixture expanding to 50 MB of output. The `doc-convert` crate must set its own small values with `limits::set_max_text_chars` and `limits::set_max_memory_bytes` before reading. Exceeding a limit is an error, not a truncated success.
6. **Unredacted output.** Output is the document's text, unredacted. CLI and MCP results carry an explicit `unredacted` label. OCR output is additionally marked as approximate (with its confidence), since recognition errors are expected. No result calls the text "anonymized" or "redacted".
7. **Identifier warning (optional).** A free, opt-in check may count matches of fixed patterns (SIN, email, phone, account-number shapes). It reports counts only. It never masks or alters output, and is not described as redaction. Whether to ship it in v1 is open.
8. **Surfaces.** The engine is exposed through one registered convert command. The app, CLI and MCP all call that command. MCP runs as `<app>-cli mcp`, requires `--automation-read-root` and `--automation-write-root`, reads input only under the read root, writes output only under the write root, and runs session admission before the protocol loop.
9. **Host app.** Proposed: a small new `apps/convert-cli` (CLI and MCP), with a thin GUI added later. It depends only on the `doc-convert` crate, not on Sign or Share crates. Final choice is open.
10. **Enterprise boundary.** Batch and folder conversion, watched folders, job history and structured field extraction belong to a future `ee/services/convert`, hosted by the firm. Structured extraction turns OCR output into fields defined by a firm admin schema, starting with receipts and invoices. Firm staff review and confirm every extracted field before it is usable; fields are never auto-accepted. It needs its own ADR. Plain OCR text stays the free surface. Usage limits are enforced only server-side there. Open code adds no throttling, counters or limits on single-file use. A batch is just a loop of single calls.
11. **Clean room.** tool-parse (lawtrepreneur org; Node, using mammoth, turndown and liteparse) may inform expected behaviour only. No code, tests or wording are copied from them or their dependencies.
12. **Dependencies.** Every new crate must be on standards/licences.md before it is added. Verified 2026-12-18 against the allowlist: the `pdf_oxide` 0.3.78 and `office_oxide` 0.1.17 trees contain only MIT, Apache-2.0, BSD, Zlib, Unicode, Unlicense and CC0-class licences. `r-efi` (Windows-only target dep, LGPL option in an `OR` expression) is not built on Linux; an all-target licence scan may still flag it. Enabling `ocr-tract` adds `tract-onnx` and `ndarray`; their licences and the OCR model weights and dictionary files (PaddleOCR family, Apache-2.0) must be verified against the allowlist and recorded with provenance before the feature ships. `pdf_oxide` and `office_oxide` use `unsafe` internally; our crate forbids `unsafe`.

## Non-goals (v1)

- Remote OCR of any kind (local OCR via `ocr-tract` is in scope; see decision 4).
- Redaction, masking or anonymization.
- Other formats (DOC, RTF, ODT, HTML, image formats other than PNG and JPEG).
- Structured field extraction in open code (see decision 10), LLM integration and cloud OCR.
- Faithful layout: columns, footnotes, headers and footers, text boxes, tracked changes and comments may be dropped or flattened. Dropped content is noted in the result, not hidden.
- Batch, folders, watching, history, quotas or throttling in open code.
- Markdown back to DOCX or PDF.

## Acceptance checks for v1

Synthetic fixtures only, created for this repo with provenance recorded. Tests assert relations, not exact output (rules 27–28).

- A text PDF yields Markdown that contains its known body phrases in source order.
- In a PDF with larger heading text, the heading line is emitted as a Markdown heading and body text is not.
- An image-only PDF with OCR models present yields OCR'd Markdown with `Ocr` provenance and a confidence value, not empty success. Without models it yields `unsupported` with a plain reason, not empty success. Both libraries return an empty string with no error for such input, so the check is ours.
- A PNG or JPEG image with OCR models present yields OCR'd Markdown with `Ocr` provenance and a confidence value. Without models it yields `unsupported`.
- OCR provenance is truthful: a page that OCRs to nothing reports `Fallback`, never `Ocr`. Mixed PDFs use native text for text pages and OCR only for scanned pages.
- A DOCX with heading styles, a bulleted list, a numbered list and a table yields headings, list items and a Markdown table with the same row and column count.
- A DOCX exceeding a limit set by `set_max_text_chars` or `set_max_memory_bytes` is rejected with an error before full expansion. The libraries' defaults do not enforce this.
- A malformed or truncated file returns an error and does not panic; both join the crate's hostile-input sweep.
- CLI and MCP results include the `unredacted` label.
- MCP refuses to start without both roots and refuses a path outside them.
- If the identifier warning ships: counts rise when fixture identifiers are added, and the output text is unchanged.
- The crate's dependency tree contains no network client (no `ureq`, `ort` or other download path; models are local files only).
- The crate has no `unsafe` block.

## Alternatives rejected

- **Build in this repository first** (`crates/doc-convert`). Rejected once `lawyerlabs/linchpin-libs` was designated for reusable Linchpin code; it would need a later move PR.
- **Build in storytold/craft-libs.** LawyerLabs does not add to or patch upstream craft-libs. `craft-pdf` has no text-extraction API, so it cannot do the PDF half anyway. Rejected for the start; a later move stays open.
- **Reuse tool-parse over HTTP for the free tier.** It is Node, not Rust (rule 11), and it would send whole documents off the device, against ADRs 0004 and 0006 and the no-network decision.
- **Shell out to pandoc.** An external binary install, a copyleft licence to verify against rule 26 (and rule 23 forbids reading GPL source), and no PDF input support. Rejected.
- **mammoth for DOCX.** JavaScript only (npm), so it would need a Node runtime (rule 11). Its style-to-markdown mapping informs our behaviour only.
- **liteparse for PDF.** Its `pdfium` C++ backend, `reqwest` and `tokio` are non-optional, and its default features pull Tesseract OCR and the `ort` ONNX runtime. It cannot be built without an HTTP client. Rejected.

## Consequences

- Staff get a free local converter in app, CLI and MCP with no upload risk from the tool itself.
- Agents can read converted text through MCP. That text is unredacted; what an agent does with it next is governed by its own policy, not by this tool.
- Scanned PDFs are served locally when OCR models are installed, with provenance and confidence; without models users see a clear `unsupported` result.
- API changes to the engine land in `linchpin-libs` first, then a `rev` move PR here. Early iteration costs two PRs per change.
- Both libraries accept untrusted input. Our own size limits and hostile-input tests are required, not optional; the libraries' defaults are not enough.
- The enterprise service can build on the same crate without changing open code.

## Open questions

- Exact heading inference from font size. A 15 pt bold PDF heading came out as `###` in a 2026-12-18 spike; if font data proves unreliable, drop heading inference from v1.
- Encrypted PDF support. `legacy-crypto` is off in our build and encrypted input was not tested.
- Whether `office_oxide`'s `default-password` feature is needed for password-protected DOCX.
- Host app: new `apps/convert-cli` or an existing CLI. Where the GUI lives.
- The admission contract's `product` enum has no convert product. It needs a contract change or a mapping decision before MCP ships.
- Whether to ship the identifier warning in v1, and its exact pattern list.
- Exact limit values for `set_max_text_chars` and `set_max_memory_bytes`.
- OCR model set and languages to ship (detection + recognition + dictionary per language), model provenance and licence record, and the CPU floor below which OCR reports `unavailable`. Model download is user-initiated only, following the Capture STT pattern.

## Amendment: OCR engine (2026-12-28)

**Status:** Proposed. The owner agreed to the direction on 2026-12-28. Merging this text approves the decision, not a release. The gates below apply first.

### Context

[A comparison on synthetic pages](../../../investigations/ocr-engine-comparison/EVIDENCE.md) tested the engine of decision 4. It found two problems:

- **It drops text without a warning.** On a clean page with 0.6 degrees of tilt, it read 8 of 45 facts, such as names and amounts. At 1 degree it read none. The user sees only the usual "approximate" note. This breaks the rule that an incomplete result never looks complete.
- **It is slow.** Fifty dense scanned pages took about 15 minutes. The [browser specification](../../specs/staff-browser-conversion.md) proposes a limit of 5 minutes.

Indra Tiny read all 45 facts on the same tilted page, and 50 pages in 17 seconds. It also rebuilds tables. It is Apache-2.0, and its models are about 1 MB together.

[A later test on real scans](../../../investigations/ocr-engine-comparison/EVIDENCE.md#real-scans) agrees. On 30 typed or printed historic pages, Indra Tiny made fewer errors than the engine of decision 4. It also showed two faults of Indra Tiny: images that hold two pages with different tilts, and narrow columns.

### Decision

1. **Engine.** Replace the OCR part of decision 4 with Indra Tiny (`datalab-to/indra-tiny`, at one fixed revision with checked file hashes). `pdf_oxide` still reads the text layer and the images of a PDF. Its OCR and `tract` are removed.
2. **Runtime.** Run the models with ONNX Runtime on the processor. This changes the "no C++ runtime, no `ort`" part of decision 4. The library ships with the release and loads from a fixed path. The download features of the `ort` crate stay off, and `doc-convert` still makes no network call.
3. **Rust only.** Write the steps around the models in Rust, in `doc-convert`. The Indra code is Apache-2.0, so it can be ported with its notices and an `ATTRIBUTION.md` row. Do not ship Python.
4. **One internal boundary.** The engine takes an image and returns lines, boxes, tables and confidence. The rest of `doc-convert`, and the app, do not depend on the engine. Each result names the engine and its version.
5. **No silent loss.** If the engine finds a line but does not read it, the page gets a note. This applies to every engine.
6. **On or off.** The models ship with the release, so Setup needs no download. An administrator can turn OCR off for the firm. Scanned pages then show "not read", with the reason.
7. **A choice of engine comes later.** Setup gets a choice only when a second engine passes the same gates. The list holds only engines that Linchpin tested and signed. It does not accept a model file from the firm. The administrator chooses for the whole firm. An OCR service outside the firm host stays out of scope.

### Gates before release

- Tests with real scans that hold no client data, including poor copies and office scanner output. The historic pages in the evidence do not pass this gate: modern leases, court forms and office scans are still necessary.
- An image that holds two pages is split and each page is read alone. If the split is not certain, the page gets a note.
- A page with narrow columns has the correct reading order, or gets a note to check the order. Confidence does not find this fault.
- A page with many lines of low confidence gets a note that it can be handwritten or not clear. Set the limit from test pages, not by estimate.
- A tilt test from 0 to 3 degrees, in the automatic tests.
- The Rust version gives the same text as the Python version on the synthetic pages.
- A correct result, or a clear mark, for table cells with more than one line. In the comparison, Indra Tiny put the second line of some cells in a separate row.
- The licence check of rule 26 for `ort`, ONNX Runtime and its bundled parts, and the models, with notices recorded.
- A review of the C++ library: only our fixed models and decoded pixels reach it, never a file from a user. Set limits for image size, memory and threads.
- Time and memory measured again on each supported host.

Until these gates pass, do not offer OCR to staff.

### Changes to the acceptance checks

- "The crate's dependency tree contains no network client (no `ureq`, `ort` or other download path)" becomes: no network client and no download path. `ort` is permitted without its download features.
- "The crate has no `unsafe` block" stays. If loading the library needs `unsafe` in our code, it needs its own decision first.

### Alternatives

- **Repair the current engine.** The tilt fault is in `pdf_oxide`. We do not patch upstream crates, and a repair does not fix the speed or give tables.
- **Keep the current models and use ONNX Runtime.** They read the tilted page. They took 8 to 9 seconds for a dense page, against 1 to 2 seconds, and they give no tables.
- **Indra Tiny on `tract`.** This avoids C++. Only one of six models loaded, and only after a change to the files. Review it again if `tract` adds the missing functions.
- **The main Indra OCR model, or OCRia-nano from LiteParse.** Their licences limit commercial use and are not on the allowlist.
- **LiteParse with Tesseract.** It adds PDFium, Tesseract and an HTTP client. The reasons in "Alternatives rejected" still apply.
- **LightOnOCR-3-0.8B.** It is Apache-2.0, but about 1 GB in its 8-bit form. It was not tested. It is a candidate for a second engine for difficult pages.

### Consequences

- The release grows by the ONNX Runtime library, about 35 MB on Linux x86-64. Each supported system needs its own copy.
- `ort` 2 is still a release candidate. Pin the exact version, and plan for changes.
- Indra Tiny reads printed Latin text only. Handwriting stays unsupported.
- We own the ported steps, and must check each new Indra version before we use it.
- Low confidence is a useful sign of handwriting or a bad page. High confidence does not prove that the text is correct, so the user must still check scanned text against the original page.
