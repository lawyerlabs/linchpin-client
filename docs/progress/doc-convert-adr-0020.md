# Local document conversion — ADR 0020 proposed

ADR 0020 proposes a free, local, single-file PDF/DOCX to Markdown converter in a new MIT/Apache `crates/doc-convert`, exposed through one registered command in app, CLI and MCP. It records the owner's 2026-12-18 decisions: no network or OCR, truthful `unsupported` for scanned PDFs, unredacted output labelled as such, and batch/watched-folder work reserved for a future `ee/services/convert`.

Nothing is implemented. No crate, command, dependency or fixture was added.

Open items: what `craft-pdf` exposes for text and font data, licence-list checks for zip and XML crates, the host app, a convert product in the MCP admission contract, the optional identifier warning, and decompression limit values.
