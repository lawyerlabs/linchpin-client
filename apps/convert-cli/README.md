# Linchpin convert CLI

Build with `cargo build --locked -p linchpin-convert-cli`. Run `convert-cli --help` for usage.

```sh
convert-cli agreement.pdf > agreement.md
convert-cli --json invoice.pdf > invoice.json
convert-cli --ocr --runtime libonnxruntime.so --models indra-tiny/ scan.pdf > scan.md
```

One file in, one file out. The converted text goes to stdout; every note, warning and error goes to stderr, so a redirect never mixes them. Nothing in this tool reaches the network, and the document never leaves the machine.

Output is the document's own text, **unredacted**: this tool does not redact, mask or anonymise anything. Every result is labelled unredacted on stderr, and in `--json` results as `"unredacted": true`. Text recognised by OCR is additionally labelled **approximate**, because recognition errors are expected; its confidence is in the structured output. A note names each page to check: lines that were not read, text that is not clear or handwritten, an image that can hold two pages, and text in columns.

`--json` prints the structured layout instead of Markdown: kind, per-page provenance and confidence, region text with bounding boxes, the name of the OCR engine, and any dropped content. Pages that produced no text are listed rather than hidden.

OCR needs two local paths that you supply. `--runtime` is the ONNX Runtime shared library, version 1.19 or later. `--models` is the directory with the files of `datalab-to/indra-tiny` at revision `3ad0f39b22b21028792139f257a80986b51ea51b`; other files are refused. `LINCHPIN_OCR_RUNTIME` and `LINCHPIN_OCR_MODELS` set them for a whole session, and the flags win over the environment. The tool never downloads them: with `--ocr` and no paths, a scan fails with the engine's own reason.

Exit codes: `0` success, `1` the conversion failed, `2` a usage error. A failed conversion writes nothing to stdout and prints the engine's plain-language reason on stderr. That is the honest result, not an empty success.

MCP is not wired up yet. The engine lives in `doc-convert` in `lawyerlabs/linchpin-libs` at one pinned `rev`; see [ADR 0020](../../docs/adr/linchpin/0020-local-document-conversion.md).
