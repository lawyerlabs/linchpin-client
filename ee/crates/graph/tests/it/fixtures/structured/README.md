# Synthetic structured fixtures

All fixtures in this directory are synthetic and hand-written for the
`linchpin-graph` structured adapters (ICS, VCF, CSV). They use only
`example.com` and `example.org` addresses, contain no real client data,
and were not copied from any real file.

Maker: Linchpin contributors, hand-written for step 7 of
`docs/plans/ontology-graph.md`. CSV records in tests are built by the
`ledger_records` fixture maker in `tests/it/structured.rs`, which
supplies caller-parsed `CsvRecord`s; the crate does not parse CSV.
`multiline.csv` is a second synthetic CSV fixture: a quoted field
spans physical lines 2-3 (embedded newline, quoted comma, `\"\"`
escapes) and the final record on line 4 has no trailing newline.
Its test mirrors the fixture with caller-parsed records and asserts
the cited line ranges survive unchanged; a future shared-library
parser must reproduce those ranges from the bytes.

Licence: these files live under `ee/`, so they are governed by
`ee/LICENSE` (Linchpin ee License), not the root MIT/Apache grants.
