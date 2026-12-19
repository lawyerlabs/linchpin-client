# Ontology graph crate scaffold and spike attempt

Scaffolded `ee/crates/graph` (`linchpin-graph`) as a separate crate from
`doc-convert`: dictated `Schema` in, `Fact`s with source provenance and
typed `Abstention`s out. Deterministic, zero-model-call labelled-line
extraction only; no schema induction, no model dependency, no
`doc-convert` coupling (input is a generic `TextUnit`).

## Spike run (deterministic baseline)

`cargo test -p linchpin-graph` — 6 tests pass, including a 20-document
synthetic corpus: 10 labelled receipts extract `Vendor`; 10 unlabelled
prose receipts abstain rather than invent. This is the baseline a
local-model extractor must beat.

## Spike not run (blocked, honestly)

The `docs/specs/ontology-anything-evaluation.md` §5 spike (local model
vs `ontology-anything`, 20 receipts / 20 invoices / 10 scanned PDFs,
entity/relation F1, unsupported-fact rate, latency/memory) could not
run: no Ollama binary or local model on this host, no
`ontology-anything` binary, and no hand-annotated corpus. Installing a
model runtime and corpus is the next step, not a scaffold change.

`cargo fmt --all --check`, `cargo clippy -p linchpin-graph --all-targets
--locked -- -D warnings`, and `cargo test -p linchpin-graph --locked`
all pass.
