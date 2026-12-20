# Ontology graph review fixes (base 6778e8f)

Assigned findings only; graph core, email and attachment. No push, merge,
PR, pin or secret changes.

- Cyclic relative dates: `Graph::resolve` is now cycle-safe (visited set);
  `Graph::from_json` rejects relative events that do not resolve through an
  acyclic anchor chain. Regressions: cyclic and self-anchored JSON loads.
- Distinctness: exact-time event identity includes citing source IDs, so
  same-second messages from one sender stay two events (synthetic
  `same-second-a/b.eml` fixtures); same-name attachments get distinct
  document entities via `add_entity_unique` keyed on the attachment source.
- Attachment citation: file-name metadata now cites the parent email's
  `Content-Disposition` header instead of a fake page 0 on the attachment.
- Type status: `Rejected` is terminal (no revival), new types enter only
  as `Proposed`, and a usable type with recorded facts cannot be demoted.
- Abstention label: one canonical `AbstentionReason::label()` used by the
  timeline; no second spelling.
- Attribution: `mail-parser` 0.11.9, `hashify` 0.2.9 and `sha2` 0.11.1
  recorded in `ATTRIBUTION.md`; thread fixture maker and licence recorded
  in the fixture README.

Verification: `cargo fmt`, `cargo clippy -p linchpin-graph --all-targets
--locked -- -D warnings`, `cargo test -p linchpin-graph --locked` (all
passing). No eval harness exists yet in this crate (plan step 11 is not
implemented); no eval checks were run or claimed. Workspace-wide checks
were not run for this graph-only change.
