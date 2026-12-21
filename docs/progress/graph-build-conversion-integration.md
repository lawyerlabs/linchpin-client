# Graph build conversion integration

`graph-build` now calls `convert_email_attachments` (the existing
`linchpin-graph-attachments` caller) instead of its metadata-only attachment
path, so attachments are ingested once, through conversion. Every
non-`Converted` outcome is printed on stderr and counted as incomplete;
fatal per-file errors are reported and do not discard partial outputs.
Zero attachments are not failures. Skipped-input handling, source citations,
duplicate-occurrence handling, and the doc-convert pin are unchanged.
Diagnostics include MIME positions, dropped-content notes and uncitable text.
Parser enumeration is not proof that every attachment was found, and mixed
Markdown/region coverage, hostile inputs and performance remain unqualified.
Synthetic end-to-end tests cover PDF regions, DOCX without regions,
unsupported and unnamed attachments, and no-attachment success.
