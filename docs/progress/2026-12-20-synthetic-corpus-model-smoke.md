# Synthetic corpus local-model smoke run

The detached evaluator can send the compile-time synthetic `.eml` corpus to a
literal loopback `glimmer-multi` endpoint, one supported text part at a time.
It sends no caller files or gold annotations, preserves raw event occurrences,
and reports invalid or skipped parts, unscored model outputs and body-event
diagnostics. The source corpus on disk is checked against the bundled bytes
before extraction, before scoring and after scoring. These checks do not
prevent concurrent replacement; the corpus must remain unchanged during a run.

A preliminary run processed 27 parts and returned 11 event candidates: four
had a matched gold quote, one matched a label with an unsupported quote, and
six were unmatched. Its diagnostic per-part p95 was about 12.9 seconds; a
review agent was also using the local model service. The runner was then
corrected to separate skipped/failed counts, source mismatches and timing
samples. A second synthetic run completed processing with no reported source
mismatch or unsupported part; attempted-part p95 was about 11.5 seconds.

A third run processed 10 matters, 21 emails and 27 text parts, with no
reported failures, skipped parts or source mismatches. It returned 11 event
candidates: six label matches, five supported quote matches, one unsupported
quote, and five unmatched predictions. Three dates matched; 29 anchored unknown
candidates and other scoring suppressors prevented per-matter date accuracy
from being reported. Attempted-part p95 was about 7.6 seconds. The saved report
is `/mnt/seagate/romeshh/tmp/linchpin-synthetic-corpus-smoke-20261220.json`.
The final reporting-only edits followed that run: empty parts now make
processing incomplete and anchored candidate counters were renamed.

None of these runs is qualification. The timing excludes complete email/page work and
attachment conversion; the gold needs semantic and participant review, body
abstentions and other formats are not scored, and network isolation was not
verified. Loopback routing alone does not establish that the model service makes
no outbound calls. `qualification` stays false and no candidate is inserted as
a usable graph fact.

The observed listener for port 8914 was `*:8914` (`ss -ltnp`), not a
loopback-only bind. Firewall policy, remote reachability and endpoint access
controls were not verified. No service or firewall configuration was changed.
The synthetic loopback requests supplied no credentials; that does not prove
whether remote requests are accepted.

On Linux, 58 evaluator/spike tests, 80 graph tests, formatting and Clippy passed.
The requests contain only the existing synthetic corpus under `ee/LICENSE`;
fixture provenance is recorded in `ee/crates/graph/eval/fixtures/README.md`.
