# Share service plan activation state

This #247 slice adds explicit Free provisioning and service-owned LP1
activation to Share's SQLite store. The store re-verifies the receipt on
each observation, rejects revision conflicts, and returns the actual
status for an exact retry after expiry. The durable observation time keeps
an expired receipt from becoming active again after a detected clock rollback.

Local Linux checks passed for the Share service, including 60 integration
tests and strict Clippy. A temporary schema-2 database kept its sender after
the schema-3 migration, acquired no plan automatically, and was refused
after setting a future schema version. The updated Docker rehearsal was
syntax-checked and remains unrun.

These are trusted service-internal store operations. Private staff admission,
Share creation accounting, and signing-journal integration are separate
slices. Arbitrary restoration of an entire older state snapshot cannot be
detected from this database alone.
