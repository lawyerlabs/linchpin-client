# Synthetic body-event diagnostics

The evaluator can score explicitly selected body-event IDs against the
synthetic body annotations by exact label and one-to-one matching. It checks
the gold quote against the annotated email hash and source span, checks each
matched prediction against its source span, reports
unresolved or unverified gold, and counts supported, unsupported, unverified
and unmatched predictions. Duplicate or unknown selected IDs are errors.

A date is credited only for a supported quote and matching absolute day.
Relative predicted or gold dates have unverified anchor chains and suppress the
date-accuracy result. Unverified or unresolved gold also suppresses it; empty input returns no
accuracy. The caller must provide all predictions, and the independently
supplied source corpus must not change during evaluation.

The result is diagnostic only. It does not review participant labels,
abstentions or semantic truth, validate all extracted facts, or establish
network isolation or qualification. The regular baseline remains inapplicable
for qualification, and model extraction is not wired to this scorer.

On Linux, all 34 combined evaluator tests, formatting and Clippy passed.
The corpus email files are unchanged; their existing synthetic provenance is
recorded in `ee/crates/graph/eval/fixtures/README.md`.
