# Firm template versions and removal

The Draft template list and review show published versions. A publisher can publish
a replacement for the latest visible version, withdraw a published version, or remove
a pending or withdrawn row. Published template IDs continue to resolve through the
authorized document read and Apply paths after removal. The existing conflict-recovery
copy remains available for unsaved edits to those documents.

The firm assigns the version after package verification. The signed package format is
unchanged. Older published records are read as version 1. Deletion removes the row from
the template list and direct template reads, and retains its sealed data for documents
and version lineage. Rehearsal uses synthetic files. A service version that predates
withdrawal does not enforce these lifecycle flags, so rollback needs the lifecycle-aware
Draft service to keep removal in effect.
