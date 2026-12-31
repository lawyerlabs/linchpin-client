# Document conversion

Status: Built, not released. Linux acceptance verified the CLI, including the
scanned-PDF position fix after the pin update. MCP was not built.

The staff app has free, single-file Convert for typed PDF and Word files, with
its screens. It needs no paid entitlement and has no per-file usage quota;
the operational size, page, time and concurrency limits still apply. It is on
in a stack that the guided setup makes. Elsewhere, a `convert` block in the app configuration turns it on (see
[`deploy/app`](../../deploy/app/README.md)). It does not read scans. Its limits are in the
[browser specification](../specs/staff-browser-conversion.md#first-part-typed-files-ocr-off).

`convert-cli` is an engineering and verification tool, not a supported way
for customers to access Linchpin.

## What staff can do

- Choose one PDF or Word file, wait, and cancel.
- See each page of a PDF beside its text. A Word file shows its text only.
- Go to the pages to check, with one button.
- Copy one page or all text, or download it as Markdown. Each output says that it is
  not redacted, and has a mark for each page that was not read.
- Use another app in the same tab. The text stays until the person closes the tab, reloads it or signs out.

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
- **Rebuild tables from scans.** A table in a scan becomes an HTML table.
- **Name the pages to check.** A note tells you that lines were not read, that
  text is not clear or can be handwritten, that one image can hold two pages, or
  that the text is in columns.
- **Convert offline.** The CLI uses local files and caller-supplied models in the acceptance run.
  This does not establish where a future browser workflow will process files.
- **Know when conversion fails.** If a file cannot be read, the tool gives a
  clear error. It never returns an empty result that looks complete.

## Limits

- **The output is not redacted.** It contains everything in the document,
  including names and account numbers. The tool states this on every result.
- **Check text from scans.** On 18 real typed or printed historic pages, 7.2% of
  the checked characters were wrong. Images that hold two pages had 19.9%. Modern
  leases, court forms and office scans are not measured yet. Check names, dates
  and amounts against the original.
- **Handwriting is not read.** The page gets a note.
- **Some scans give no text.** A PDF can hold JBIG2 or JPEG 2000 images, and some
  office scanners make them. They are not decoded. The page gets a note.
- **One file at a time.** No batch conversion.
- **The text-recognition files must be supplied.** These are the ONNX Runtime
  library and the Indra Tiny models. The tool never downloads them. The Linchpin
  release does not contain them yet.
- **Windows text recognition is unverified at run time.** The `linchpin-libs`
  Windows CI job builds the `ocr` feature and runs the tests that need no models.
  No Windows run has read a scan.

## Records

- ADR: [0020 Local document conversion](../adr/linchpin/0020-local-document-conversion.md)
- Plan: [doc-convert implementation](../plans/doc-convert-implementation.md)
- Acceptance: [v1 acceptance run](../../investigations/doc-convert-acceptance-v1/EVIDENCE.md)
- Windows CI: `lawyerlabs/linchpin-libs` workflow `ci.yml`, job "Windows (check,
  test)"; passed on PRs #4–#7.
- Engine choice: [OCR engine comparison](../../investigations/ocr-engine-comparison/EVIDENCE.md)
- Spike evidence: [OCR spike](../../investigations/doc-convert-ocr-spike/EVIDENCE.md),
  [M0 spike progress](../progress/doc-convert-ocr-m0-spike.md)
- Progress: [linchpin-libs pin](../progress/linchpin-libs-pin.md),
  [convert-cli](../progress/convert-cli-offline-app.md)
- Code: [`apps/convert-cli`](../../apps/convert-cli/README.md); engine is the
  `doc-convert` crate in `lawyerlabs/linchpin-libs`, pinned in the root
  `Cargo.toml`.

## Next

1. Fix the misleading `convert-cli` message for an image without `--ocr`
   (acceptance finding B).
2. Pass the [gates of ADR 0020](../adr/linchpin/0020-local-document-conversion.md#gates-before-release)
   before staff get text recognition.
3. Decide when to turn Convert on in a release.
