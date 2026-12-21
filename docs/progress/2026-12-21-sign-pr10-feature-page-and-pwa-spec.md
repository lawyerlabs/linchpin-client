# Sign PR 10: feature page and PWA spec catch-up

Date: 2026-12-21. Branch `docs/sign-pr10` (from `dev`).

ADR 0024 requires `docs/features/document-signing.md` and the Sign PWA
specification to change when each capability ships, not before. This
updates both for the capabilities merged in #128 (lifecycle stack),
#129 (sequential-signing entitlement) and #137 (browser lifecycle
surface):

- Feature page: sequential signing (paid plan, up to 10 signers),
  post-Send progress, filed records on the firm's server, completed
  copies and owner notices, sending for a linked colleague. The
  "sequential refused" limit is replaced by the paid-plan gate, and the
  page now states filed records are not backed up yet.
- PWA spec: lifecycle user stories 41–47, the poller and filed-record
  behaviour in the Sign email section, the destination as the
  firm-stack store's label, `sign.submission.*` under the member-link
  rule (policy version 4), and lifecycle tests. Completion behaviour
  defers to `docs/specs/sign-completion-lifecycle.md`.

Not claimed: the hosted signing-service contract is still unimplemented
in `linchpin-ops`, and no staging qualification has run. The feature
page stays "In development" and the spec's out-of-scope section says so.
