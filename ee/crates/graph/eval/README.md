# linchpin-graph-eval — Step 11

Synthetic annotated corpus and reusable scoring harness for
`linchpin-graph` (`docs/plans/ontology-graph.md` §6 step 11, §7 gates).
All fixtures are synthetic, hand-generated, `example`-domain only.
Provenance and licence: see `fixtures/README.md` (maker, Step 11
commit, `ee/LICENSE`).

## Layout

- `fixtures/corpus/<matter>/` — 10 matters, 21 `.eml` threads, 6 with
  base64 attachments (pages split on form feeds), plus `gold.json` per
  matter: header-scored entities/relations/events/abstentions and
  `body_facts` (body/attachment facts only a step-9 body extractor can
  produce) kept pending, never scored as pass or fail.
- `src/lib.rs` — gold loading, deterministic candidate builder
  (`build_matter`), `score_with_root`, `p95_ms`, gates. `score` without
  a source root leaves evidence unverified.
  The scorer takes any `Graph`, so a model pipeline plugs in by
  producing a graph and per-email latencies.
- `src/main.rs` — prints the per-matter + aggregate report as JSON.

## Run

```sh
cargo test --manifest-path ee/crates/graph/eval/Cargo.toml
cargo clippy --manifest-path ee/crates/graph/eval/Cargo.toml --all-targets -- -D warnings
cargo run --manifest-path ee/crates/graph/eval/Cargo.toml
```

Detached from the workspace on purpose (own `[workspace]` and lockfile);
integrate into the workspace only when the operator decides.

An additional `spike` binary sends only a bundled synthetic fixture to a
literal loopback model endpoint, with proxies and redirects disabled. It
returns pending candidates and source byte offsets, not reviewed facts.
Its transport timeout is not the performance gate. Neither a successful
call nor an anchored quote establishes semantic support or qualification.

```sh
# Replace 1234 with the local model endpoint's port.
cargo run --manifest-path ee/crates/graph/eval/Cargo.toml --bin spike -- 127.0.0.1:1234
```

## What this does and does not prove

Scores 1.0 on header gold prove the harness and corpus agree with the
deterministic adapters (steps 1–5). They are **not** spike results and
do not claim the §7 gates for a model extractor: `gate_applicable` is
false wherever `body_facts` are pending, and `meets_gates()` returns
false there. The evaluator reopens the cited source under the matter
directory, checks path containment and its recorded SHA-256, then checks
the gold evidence against the cited header, attachment name or exact MIME
text span and the mention. The matter directory and its contents must be
supplied independently of the graph being evaluated: graph-provided paths and
hashes cannot establish a source's authenticity. Keep the corpus and its
directory structure unchanged during evaluation; the path check and file read
are separate operations and do not protect against concurrent replacement.
This check does not prove semantic support or verify converted attachment pages. MIME text
verification is limited to the email adapter's supported plain-text encodings.
The mention must match its resolved span exactly; the gold evidence needle is
matched case-insensitively within that span.

Fabricated text, changed or missing sources, escaping paths, ambiguous
headers, unsupported MIME content, and unsupported locators (Page/Lines/Cell)
make a matched fact unverified and unassessed. Unmatched predictions are also unassessed.
Either blocks `meets_gates()` and neither dilutes the unsupported rate.
The gate remains inapplicable until body, wrong-merge and network evidence
is established. Matching is one-to-one, so duplicate predictions cannot
match the same gold fact twice.

The pending body annotations include `source_span`: an email filename, MIME
child-index path and half-open byte range in the parser's part contents
(UTF-8 for text). The corpus test
checks that each quote matches those bytes. This is an annotation audit only:
the scorer does not yet verify body predictions against these spans. A quote
existing in a source also does not establish the fact's meaning or its
participants. Some participant labels appear to rely on email correspondence
rather than an explicit participant statement and require independent semantic
review before the annotations can be used as qualification gold.

`score_body_events` is a separate diagnostic for explicitly selected event
IDs. It matches exact labels one-to-one, checks the gold quote against the
independently recorded email SHA-256 and checks the
prediction's cited source, and reports unresolved or unverified gold and
unmatched, unsupported or unverified predictions. A correct date counts only
when the matching quote is verified. The denominator is the larger of the
dated-gold and selected-prediction counts; empty input, unverified or unresolved gold, or any
relative gold date or selected relative prediction whose anchor chain has not been checked produces no date
accuracy. Unresolved gold dates are counted separately and excluded from the
dated-gold count. The caller must submit every body-event
prediction; omitting one would make the diagnostic incomplete. This function
does not assess participant correctness or abstentions, prove semantic truth,
or report a qualification pass. The regular baseline still leaves all body
facts pending.

## Synthetic corpus model smoke run

```sh
scripts/cargo-local.sh run --manifest-path ee/crates/graph/eval/Cargo.toml \
  --bin corpus-spike --locked -- 127.0.0.1:8914
```

Developer-only: sends only compile-time bundled synthetic email text parts
to a literal loopback `glimmer-multi` endpoint. No caller files, content,
credentials or gold annotations are sent, and no candidate becomes a usable
graph fact. On-disk scoring sources are checked against the bundled bytes
before extraction, before scoring and after scoring; this does not prevent
concurrent replacement, so keep the corpus unchanged during a run. Exit 0
means processing completed only — it does not imply any metric passed, and
a matter may still be unscored (`date_accuracy: null`). Unscored outputs
(invalid/unanchored abstentions, unknown or non-event candidates, duplicate
event occurrences merged by graph identity, unmatched or unverified
predicted events) suppress the affected date accuracy. The attempted-part p95 is diagnostic
only and excludes skipped parts and attachment conversion. `qualification`
is always false; this does not qualify other formats or network isolation.
