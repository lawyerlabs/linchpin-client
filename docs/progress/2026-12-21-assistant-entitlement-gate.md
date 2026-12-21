# Assistant entitlement gate (branch `feat/assistant-entitlement-gate`)

ADR 0019's entitlement library landed in #135, which unblocked the
authority read path. This slice wires it up:

- **Share** (`ee/services/share`): `plan_usage_modules` now returns a row
  for every verified LM1 module grant, not only `share`. A stored row
  that fails verification is omitted (fail closed). Chat grants surface
  as `Included`/`Expired` with no usage fields, per ADR 0019 decision 7
  (no metered cap for chat in v1). Legacy snapshots are unchanged.
- **`services/app` assistant**: loopback (real) mode requires
  `has_module(Chat)` from the Share plan snapshot via the existing plan
  bridge. Missing plan bridge, any read error, or no chat row all fail
  closed with `not_entitled` and zero model calls. Mock mode is a
  synthetic-only development mode and is not entitlement-gated.

Tests: Share `chat_lm1_grant_surfaces_as_module_row_without_touching_share_row`;
app `loopback_preflight_fails_closed_without_chat_grant` and
`loopback_preflight_passes_entitlement_gate_with_chat_grant` (11/11
assistant integration tests pass).

## Still blocked — not buildable by agent alone

- **Frontend:** the staff-chat surface spec (PR #95) is still unmerged
  and design-only. Building the UI against an unapproved spec would
  pre-empt the owner review; the API surface is frozen by the contract
  and the mock, so the frontend can be built immediately after #95
  lands.
- **B6 thresholds:** latency/memory thresholds are owner decisions
  (plan M0: model chosen, thresholds not yet measured). Measure first,
  agree thresholds, then demonstrate a pass.
- **Human grounding review:** B6 requires a human reviewer judging
  citation quality on synthetic cases; no agent can substitute.
- **Redacted-only ADR amendment:** until it clears, synthetic fixtures
  only and no client data.
- **B3 pin:** `linchpin-local-ai` still not on `linchpin-libs` main;
  the interim loopback client in `services/app` remains.

## Follow-up: B3 pin

`linchpin-libs` PR #31 promoted `dev` to `main` (`42fdfd5`), putting
`linchpin-local-ai` on `main`. The client pin PR (`feat/assistant-local-ai-pin`)
unifies all `linchpin-libs` pins at that rev and rewires
`LoopbackProvider` onto `LocalAiClient`. The Go completion endpoint
remains the binding-verified seam for the OpenRouter route.
