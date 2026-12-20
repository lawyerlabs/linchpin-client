# Graph source parent cycle validation

`Graph::validate` now walks each source's `parent` chain and rejects
self-parent and multi-source cycles on `from_json` load, using the
existing `GraphError::InvalidJson` pattern. Missing-parent handling,
valid root/child chains, and source-kind handling are unchanged;
`Graph::add_source` is unchanged.

Tests added in `ee/crates/graph/tests/it/main.rs`:
`from_json_self_parent_source_is_rejected`,
`from_json_multi_source_parent_cycle_is_rejected`,
`from_json_missing_indirect_source_parent_is_rejected`, and
`from_json_valid_source_chain_loads`. The two cycle tests failed
before the fix and pass after it. Missing parent references are checked
before traversing chains so malformed input cannot cause an indexing panic.

Verification: `scripts/cargo-local.sh test -p linchpin-graph --locked`
and `scripts/cargo-local.sh clippy -p linchpin-graph --all-targets --locked -- -D warnings`.
