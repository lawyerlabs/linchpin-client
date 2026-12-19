# Document conversion: build sequence and OCR spike

The [build plan](../plans/doc-convert-implementation.md) separates the native PDF/DOCX CLI, offline OCR, and MCP admission into independently verifiable slices. The pinned PDF library gates automatic OCR on `ocr`; its direct page helper processes only the largest embedded image. The first OCR spike must prove the explicit `ocr-tract` path and report its coverage before implementation commits to it. No code, dependencies, or models were added.
