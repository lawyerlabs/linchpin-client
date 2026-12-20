# Document conversion

Status: Built, not released. Last updated 2026-12-20.

## What a customer can do

- **Convert PDFs and Word files to text.** Give it a PDF or Word (.docx) file.
  The text comes back with headings, lists and paragraphs kept in order.
- **Read scanned documents.** With text recognition turned on, it reads the
  words in a scanned PDF or a PNG or JPEG image.
- **See how the text was produced.** Each page shows whether its text came from
  the document itself or from text recognition. Text recognition output is
  marked as approximate.
- **Keep documents private.** Conversion runs on the customer's computer. It
  needs no internet connection, account or cloud service. Nothing is uploaded.
- **Know when conversion fails.** If a file cannot be read, the tool gives a
  clear error. It never returns an empty result that looks complete.

## Limits

- **The output is not redacted.** It contains everything in the document,
  including names and account numbers. The tool states this on every result.
- **Check text from scans.** On synthetic test documents, text recognition got
  about 95% of the text right and every date and amount checked. Real scans
  have not been measured.
- **One file at a time.** No batch conversion.
- **Tables from scans become lines of text.** Rows and columns are not rebuilt.
- **Command line only.** No point-and-click version in the app, and no MCP tool.
- **The text-recognition model files must be supplied.** The tool never
  downloads them.
- **Windows text recognition is unverified at run time.** CI compiles it on
  Windows, but no Windows run has read a scan.

## Records

- ADR: [0020 Local document conversion](../adr/linchpin/0020-local-document-conversion.md)
- Plan: [doc-convert implementation](../plans/doc-convert-implementation.md)
- Spike evidence: [OCR spike](../../investigations/doc-convert-ocr-spike/EVIDENCE.md),
  [M0 spike progress](../progress/doc-convert-ocr-m0-spike.md)
- Progress: [linchpin-libs pin](../progress/linchpin-libs-pin.md),
  [convert-cli](../progress/convert-cli-offline-app.md)
- Code: [`apps/convert-cli`](../../apps/convert-cli/README.md); engine is the
  `doc-convert` crate in `lawyerlabs/linchpin-libs`, pinned in the root
  `Cargo.toml`.

## Next

1. Run the ADR 0020 v1 acceptance checks with `convert-cli`.
2. Run text recognition on Windows and record the result.
3. Ship `convert-cli` in a Linchpin release.
