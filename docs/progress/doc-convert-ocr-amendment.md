# Doc-convert: local OCR amendment to ADR 0020

ADR 0020 is amended to include local OCR: `pdf_oxide` 0.3.78 with the
`ocr-tract` feature (pure-Rust `tract-onnx` DBNet++/SVTR backend, local
model files only, no `ureq`/`ort`, no network). Scanned/image-only pages
are OCR'd per page with truthful provenance and confidence; missing models
report `unsupported`. Remote OCR remains out of scope.

An implementation plan is recorded at
`docs/plans/doc-convert-implementation.md`: licence gate first, then the
`crates/doc-convert` engine, CLI/MCP surfaces, an OCR quality gate, and
hardening. Nothing is implemented.
