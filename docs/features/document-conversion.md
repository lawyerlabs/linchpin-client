# Document conversion

Status: Built, not released. Last updated 2026-12-20. Linux acceptance run:
7 of 9 checks pass, 1 passes with a defect, MCP not built.

There is no customer browser workflow for conversion yet. The existing
`convert-cli` is an engineering and verification tool, not a supported way
for customers to access Linchpin.

## What the engine can do

- **Convert PDFs and Word files to text.** Give it a PDF or Word (.docx) file.
  The text comes back with headings, lists and paragraphs kept in order.
- **Read scanned documents.** With text recognition turned on, it reads the
  words in a scanned PDF or a PNG or JPEG image.
- **See how the text was produced.** With `--json`, each page shows whether its
  text came from the document itself or from text recognition, with a
  confidence value for recognised text. The default Markdown output has no
  per-page detail; it adds one note when any text came from recognition,
  saying the output is approximate.
- **Convert offline.** The CLI uses local files and caller-supplied models in the acceptance run.
  This does not establish where a future browser workflow will process files.
- **Know when conversion fails.** If a file cannot be read, the tool gives a
  clear error. It never returns an empty result that looks complete.

## Limits

- **The output is not redacted.** It contains everything in the document,
  including names and account numbers. The tool states this on every result.
- **Check text from scans.** On synthetic test documents, recognised text had
  a similarity of about 0.95 to the source text (a character-sequence score,
  not a word-accuracy rate). Errors occurred: "March" was read as "MarCh", and
  `$4,250.00` was read as `$4.250.00`. Check names, dates and amounts against
  the original. Real scans have not been measured.
- **One file at a time.** No batch conversion.
- **Tables from scans become lines of text.** Rows and columns are not rebuilt.
  The spike found no table on any scanned fixture; table rebuilding is out of
  scope for v1 (OCR spike evidence, "Score").
- **Text from scans comes out as one paragraph.** The words and their order are
  right, but line breaks and headings are lost.
- **Word positions from scanned PDFs are wrong in the current pin.** The text
  is correct, but the page positions in the `--json` output are not. The fix is
  on `linchpin-libs` `main` at `51e2b0f`. It reaches `convert-cli` when
  `linchpin-client` PR #82 moves the pin.
- **The text-recognition model files must be supplied.** The tool never
  downloads them.
- **Windows text recognition is unverified at run time.** The `linchpin-libs`
  Windows CI job compiles the `ocr` feature (`cargo check -p doc-convert
  --features ocr` on `windows-latest`), and it passes. No Windows run has read a
  scan. The earlier spike could not cross-compile for Windows from Linux; CI
  replaced that check.

## Records

- ADR: [0020 Local document conversion](../adr/linchpin/0020-local-document-conversion.md)
- Plan: [doc-convert implementation](../plans/doc-convert-implementation.md)
- Acceptance: [v1 acceptance run](../../investigations/doc-convert-acceptance-v1/EVIDENCE.md)
- Windows CI: `lawyerlabs/linchpin-libs` workflow `ci.yml`, job "Windows (check,
  test)"; passed on PRs #4–#7.
- Spike evidence: [OCR spike](../../investigations/doc-convert-ocr-spike/EVIDENCE.md),
  [M0 spike progress](../progress/doc-convert-ocr-m0-spike.md)
- Progress: [linchpin-libs pin](../progress/linchpin-libs-pin.md),
  [convert-cli](../progress/convert-cli-offline-app.md)
- Code: [`apps/convert-cli`](../../apps/convert-cli/README.md); engine is the
  `doc-convert` crate in `lawyerlabs/linchpin-libs`, pinned in the root
  `Cargo.toml`.

## Next

1. Merge PR #82, which moves the pin to the word-position fix (acceptance
   defect A). Then remove the word-position limit above.
2. Fix the misleading `convert-cli` message for an image without `--ocr`
   (acceptance finding B).
3. Run text recognition on Windows and record the result.
4. Define a browser workflow on the firm's Tailscale-only staff workspace
   before offering conversion to customers.
