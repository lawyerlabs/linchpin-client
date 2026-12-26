# Build plan: Rust AI assistant (first slice)

**Note (2026-12-26):** PRs #95, #123 and #125 and `linchpin-libs` PR #29 are merged.
Text below that calls them open, draft or unmerged is history. The assistant API is off
by default, uses synthetic sources and has no screen. It is not qualified.

Status: active. Source of truth: the staff chat surface spec, PR #95
(owner-approved 2026-12-20; unmerged — track its landing and reconcile
this plan if its final text changes). Start each branch from current
`origin/dev` and target `dev`. One task per branch and PR.

**First slice:** `answer-from-sources` — a signed-in staff member
selects documents, asks one question, and receives a draft answer with
citations. No tools chosen by the model, no saved history, no CLI as a
product, no cloud model, no fallback route. The backend owns the
contract, mock, workflow core and provider client; the frontend owns
every screen and builds against the contract from day one.

## Order and merge gates

| Step | What | Gate / dependency |
|---|---|---|
| B1 | Contract: `docs/specs/assistant-answer-contract.md` (PR #125) | Frontend owner reviews before merge |
| B4 | Workflow core in `ee/crates/assistant` (PR #123, draft) | Guarded single provider call against the `ChatProvider` trait; need not wait for the HTTP client |
| B3 | Provider client in `linchpin-libs` (PR #29) | **Done on `feat/assistant-local-ai-pin`:** `linchpin-local-ai` promoted to `linchpin-libs` main (`42fdfd5`, PR #31); all client pins unified at that rev and `LoopbackProvider` now adapts `LocalAiClient`. |
| B2 | Mock service implementing the contract exactly | **Landed on `feat/assistant-mock-b2`:** `services/app` mock mode, all `mock:*` scenarios, integration tests. |
| B5 | Real service in `services/app` | **First slice landed (#136); entitlement gate added on `feat/assistant-entitlement-gate`:** loopback mode now requires a verified `chat` module grant (ADR 0019) read through the plan bridge — Share exposes verified non-`share` module rows in `plan_usage_modules`, and any read failure or missing grant fails closed with `not_entitled` and zero model calls. |
| B6 | Qualification | B5 + frontend integration + evidence → release review |

Handoffs: after B1, the contract and reason-code table go to the
frontend; after B2, the mock and how to start it; after B5, the real
endpoint behind the same contract. Any reason-code or field change is a
contract update the frontend reviews before it merges.

## Design decisions (recorded)

- Validation is a plain pre-guard check in the workflow core, not a
  guard Stage; the pipeline's own `max_len` covers size.
- Sources enter the guard as untrusted data (`Role::Tool`); the guard
  may rewrite system/user text but source text must pass through
  unrewritten, so citation identity cannot be swapped.
- The guard pipeline must be fail-closed; the core refuses a
  fail-open pipeline rather than calling the provider.
- The provider client lives in `linchpin-libs` (loopback exception to
  rule 8, #27 merged): literal loopback IPs only, no redirects, no
  proxies, finite timeouts, response cap.

## Gates outside this plan

| Gate | State (2026-12-20) | Blocks |
|---|---|---|
| ADR 0004/0006 redacted-only amendment | 0004 Proposed; 0006 provisional, synthetic only | Any non-synthetic input; shipping beyond synthetic-only |
| Entitlement (ADR 0019) | Proposed, needs owner approval | B5 enablement — receipt integration may be separate, but the service must fail closed (`not_entitled`, zero model calls) until an entitlement authority exists |
| M0 model decision | Model chosen: `glimmer-multi`; thresholds not yet measured | Release, not mock development |
| Staff chat surface spec | PR #95 open, owner-approved | Final UI acceptance; B1 depends on its landing |
| ADR 0010 MCP admission | Proposed, not implemented | MCP exposure (out of scope) |

Until the redaction/vault, route/egress, retention, permissions and
resource-limit gates clear, every test and run uses synthetic fixtures
only. Step 0 approval is not client-data or deployment approval.

## Qualification (B6)

Qualify citation-bearing grounded answers on synthetic selected
documents — including unsupported questions and injected source text —
with human grounding review, latency and memory evidence. Measure
first, agree thresholds with the owner, then demonstrate a pass before
enabling the feature. Mock development need not wait for thresholds.

## Superseded

The M0–M4 / CLI-first / tool-loop order previously in this file, and
the #80 port spec's CLI-first sequence, are superseded for the first
slice. Tools, saved history, CLI and entitlement receipts return only
as separate milestones, each with its own UX review.
