# Synthetic local extractor spike — review fixes

Corrected the review findings in `ee/crates/graph/eval/src/spike.rs`:

- Public network entry is now only `extract_synthetic(SocketAddr)`: it
  submits fixed bundled fixture bytes (`fixtures/synthetic-source.txt` via
  `include_str!`) and constructs the `glimmer-multi` JSON prompt itself.
  No caller-supplied paths, text, payloads, or credentials. The HTTP
  function `fetch_chat_completions` is now private.
- Developer CLI `spike` accepts exactly one literal loopback `SocketAddr`
  argument (no DNS) and prints only counts and byte offsets, never model
  or fixture text.
- Candidates carry exact byte `span` offsets into the bundled fixture;
  evidence absent or occurring more than once abstains. Event candidates
  with no valid date abstain. Unknown types stay separate; nothing writes
  graph facts.
- Preserved: `proxy(None)`, `max_redirects(0)`, 2xx-only, 60s timeout,
  header/body bounds, no DNS, loopback-only.

Verified with `scripts/cargo-local.sh`: full eval suite 24 + 13 spike tests and one unit regression
pass (new: synthetic-only entry/span, ambiguous evidence, missing
event date, proxy-env isolation via CLI subprocess, CLI literal/loopback
rejection), clippy `--all-targets -D warnings` passes, `cargo fmt --check`
passes. A first local-model attempt timed out at 5s; the transport timeout
was raised to allow functional measurement. A subsequent call to the local
`glimmer-multi` endpoint returned one pending candidate and two proposed-type
candidates in 7,557 ms. A repeat after the review fixes returned one
pending candidate, two proposed types, and one abstention in 8,285 ms. This single synthetic run is not a p95 measurement,
an independent semantic assessment, a blocked-network test or qualification.
