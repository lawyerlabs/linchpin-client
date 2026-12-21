# Graph converted-attachments caller

The separate `ee/crates/graph-attachments` crate calls the existing pinned
`doc-convert` and passes citable regions to `linchpin-graph`. The graph crate
still does not depend on the converter, and the converter pin is unchanged.
It checks the email source kind and whole-message hash before mutation, applies
input and MIME-tree limits, and uses checked MIME bytes and conservative filename
resolution. Each attachment outcome reports conversion, partial content,
unsupported input, ambiguity, duplication or failure. Failed graph insertion
leaves no partial attachment record.

PDF regions retain page, box, provenance and confidence. DOCX text without
page regions is reported as uncitable; dropped conversion notes are surfaced.
The report describes only parser-enumerated occurrences and does not establish
complete email or document coverage, fact review, or model qualification.
The converter and MIME parser have not been qualified against all hostile
inputs. The caller is not yet wired into a user-facing workflow.

Synthetic tests cover source mismatch, malformed transfer encoding, ambiguous
filenames, duplicate occurrences, PDF citations, region-less DOCX, nesting
limits and atomic insertion. Fixture provenance is recorded in the crate's
`ATTRIBUTION.md`.
