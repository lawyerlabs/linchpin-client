# Assistant B2/B5 first slice (branch `feat/assistant-mock-b2`)

Built as far as the current gates allow, synthetic fixtures only:

- **Go policy:** `answer-from-sources` is assignable on the
  `staff-assistant` surface through the existing approve → grant →
  assign flow; stale revision, unassigned, generation rotation and
  revocation fail closed (`internal/modelpolicy` tests).
- **Go dispatch:** `POST /v1/workflows/answer-from-sources/completions`
  admits under the shared `AdmissionGate`, authorizes the exact
  model/route/credential generation, and verifies the resolved binding
  before any provider call; mismatched bindings fail closed with zero
  provider calls (`workflow/completion_test.go`).
- **Rust service (`services/app`):** `POST /app/assistant/api/preflight`
  and `/runs` per `docs/specs/assistant-answer-contract.md`, with
  exact-origin + session checks normalized to `{"reason": ...}`,
  preflight-token binding (user, ordered sources, versions, revision,
  15-minute expiry), and the B2 `mock:*` scenarios. Without an
  `assistant` config section the routes return `not_entitled` (zero
  model calls). Loopback mode dispatches through the
  `linchpin-assistant` core to the Go completion endpoint on a literal
  loopback address only.
- **Tests:** 9 assistant integration tests in `services/app/tests/it/assistant.rs`
  (preflight, denied sources, origin/session, unknown fields, supported/
  unsupported/partial, error-pre/error-post, expired token, stale
  revision, fail-closed, loopback host validation); full `linchpin-app`
  and `linchpin-assistant` suites pass; `ee/services/ai-workflows` Go
  tests pass.

## Not done, and why

- **B3 pin:** `linchpin-local-ai` is not merged on `linchpin-libs`
  main (verified 2026-12-20: only `doc-convert` + `linchpin-guard`).
  The loopback client is an interim in `services/app`; pin and replace
  it when the crate lands.
- **B6 qualification:** blocked on frontend integration, owner
  thresholds for latency/memory, and human grounding review. No
  client data used; synthetic only.
- **Enablement:** blocked on the ADR 0019 entitlement authority and
  the redacted-only ADR amendment; the service stays fail-closed.
- SSE deltas are buffered before flush in the current implementation;
  true streaming/cancellation transport is a follow-up.
