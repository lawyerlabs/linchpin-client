# Stage 3 evidence verification (eval only)

`ee/crates/graph/eval` no longer trusts `Mention.text` as evidence.
`score_with_root` re-opens cited `.eml` files under the matter directory,
requires canonical path containment and a SHA-256 match against the recorded
source hash, then checks the gold needle against the actual header value
(unfolded) or MIME-part attachment name at the cited locator. Fabricated
mention text, changed/missing sources, ambiguous duplicate headers, escaping paths, malformed locators and
unsupported locators (Page/Lines/Cell) count as `unverified_facts` and
`unassessed_facts`, blocking `meets_gates()`. `score()` without a root
verifies nothing. `gate_applicable` remains `false` until body, wrong-merge
and network gates are established.

Checks run: `scripts/cargo-local.sh fmt`, `clippy --all-targets -D warnings`,
`cargo test` (24 passed on Linux) for `ee/crates/graph/eval`. The evaluator reuses the
graph's existing pinned `mail-parser` dependency. Remaining risk: Page/Lines/Cell evidence is unverified by design in
this stage; body-fact verification is still pending. The caller must supply
the source corpus independently: graph-provided paths and hashes do not
establish source authenticity.
