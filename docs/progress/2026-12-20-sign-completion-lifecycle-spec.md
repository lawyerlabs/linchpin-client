# Sign completion lifecycle specification

- Added [ADR 0024](../adr/linchpin/0024-browser-sign-completion-lifecycle.md) and the
  [back-end specification](../specs/sign-completion-lifecycle.md). No code changed.
- Read without a credential: the pinned Documenso test image's `/api/v2/openapi.json`.
  It lists recipient `signingStatus`, envelope `COMPLETED`/`REJECTED`/`CANCELLED`,
  certificate and audit-log PDF routes, and no webhook routes. This is a candidate
  contract, not proof of behaviour.
- Found by reading `services/app/src/sign_drafts.rs`: the 30-day sweep removes drafts
  that hold accepted or `outcome_unknown` submissions. The spec makes the fix the first PR.
- Not run: no build, no tests, no live provider, no mail.
