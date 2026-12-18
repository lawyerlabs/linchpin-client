# Plan binding readiness

The mixed-deployment evidence now includes a negative boot test against
Share and Sign. After accepted operations were persisted, both services
restarted with invalid plan configuration. The existing Share link opened
with its original note, and the Sign client recovered its accepted request.
New Share publication and new Sign dispatch were refused. The Sign provider
stub saw no additional calls.

Share now requires a verified installation binding and ledger at publication,
including against a fresh database. Sign's production service also requires
a binding to dispatch. This supersedes the earlier compatibility note about
unprovisioned installations. An operator must verify and provision plan state
before enabling new work. The updated [operator procedure](../../linchpin/contracts/firm-apps/workflows/plan-usage-operator.md)
covers Share Compose configuration. Compose configuration parsed locally. The
Docker deployment rehearsal was not run.

The updated mixed proof passed at `e3b77e826` (Share, Auth and Admin) and
`e5a1e1a91` (Sign). Share server tests and strict Clippy passed. The Sign race
suite passed with the native submission probe required, and Go vet passed.
Both integration branches remain local.
