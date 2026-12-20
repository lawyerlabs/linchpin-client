# Build plan: Rust AI assistant (port spec M0–M4)

Status: scaffold; no implementation. Source: [AI assistant port spec](../specs/ai-assistant-port.md). Start each branch from current `origin/dev` and target `dev`. One task per branch and PR.

**First usable slice:** a developer runs a CLI against a loopback model, asks a question over synthetic converted documents, and gets a guarded answer that can call one read-only tool. No web panel, cloud route, matter tools, MCP exposure or entitlement in this slice.

## Gates outside this plan

| Gate | State on `dev` (2026-12-20) | Blocks |
|---|---|---|
| ADR 0004/0006 redacted-only amendment | 0004 Proposed; 0006 provisional, synthetic only | Any non-synthetic input; shipping beyond the synthetic-only CLI |
| M0 local model decision | Model chosen: `glimmer-multi`; thresholds not yet measured | Real-model runs until Task 1 records results |
| Staff chat surface spec | PR #95 open | T8 |
| ADR 0019 per-module entitlements | Proposed, needs owner approval | T9 receipt check |
| ADR 0010 MCP admission | Proposed, not implemented | MCP exposure (out of scope) |

Until the first gate clears, every test and run uses synthetic fixtures only.

## Reuse decisions

- **Guard:** `linchpin-guard` at the pinned `4c64d03`. Every model-bound turn runs the pipeline; tool output enters as `Role::Tool`. No new guard crate.
- **Data model:** `craft-ai-core` for connections, endpoint loopback detection, consent and the history record shape. Do not add a parallel model.
- **Provider client:** `craft-ai::OpenAiCompat` is text-in/text-out with one user message. It cannot send history, tool definitions or tool results, and it does not stream. Decision (owner, 2026-12-20): build a `craft-ai`-modelled crate in `lawyerlabs/linchpin-libs` (Apache-2.0, attribute `storytold/craft-libs`) with messages, tool calls and streaming. Task 3 lands there first, then a `rev` move here.
- **Loopback policy:** the graph-eval spike (PRs #104, #110, unmerged) already enforces literal loopback, no proxy and no redirects. Match that policy; do not depend on the eval crate.

## Phase 0: Provider decision (spec M0)

### Task 1: Qualify `glimmer-multi` for tool use

**Description:** Measure `glimmer-multi` on a synthetic tool-calling corpus on the reference hardware. Measure first, then set thresholds with the owner.

**Reference hardware (owner, 2026-12-20):** the current development machine: AMD Ryzen 5 5500 (6 cores, 12 threads), 60 GB RAM, AMD Radeon RX 7900 XTX (24 GB VRAM), Linux x86_64. Windows hardware is not yet defined.

**Acceptance criteria:**
- [ ] Synthetic corpus covers plain Q&A, single tool call, multi-round tool calls, tool-limit hit and a tool result containing injected instructions.
- [ ] Tool-call format validity, task success, p50/p95 latency and peak memory on the reference hardware.
- [ ] Owner-approved thresholds recorded in the spec and a progress fragment.

**Verification:** progress fragment holds commands, model digests, licences and raw results.
**Dependencies:** None. **Files:** `docs/progress/`, `docs/specs/ai-assistant-port.md`, optional harness under `investigations/`. **Scope:** M.

### Checkpoint: owner approves thresholds before Phase 1 relies on real-model behaviour. Tasks 2–5 can proceed against a mock server.

## Phase 1: Assistant core crate (spec M1)

New crate `ee/crates/assistant` (under `ee/LICENSE`), added to the root workspace. Port behaviour from the spec §1, not Go source; record provenance in each PR.

### Task 2: Message types and request validation stage

**Description:** Define request and history types and port request validation as the first guard `Stage`.

**Acceptance criteria:**
- [ ] Limits enforced: 256 KiB request, ≤20 history messages, ≤8,000 runes per message, ≤5 attachments.
- [ ] Replayed history accepts only user and assistant turns; system and tool messages and tool fields are rejected.
- [ ] Validation runs as a `linchpin-guard` stage and refuses with a typed reason.

**Verification:** boundary tests for each limit (at, over); `cargo test -p <assistant crate>`, fmt, Clippy.
**Dependencies:** None. **Scope:** S.

### Task 3: Loopback provider client with tool calls

**Description:** Chat-completions client that sends history, tool definitions and tool results to a loopback endpoint only. Lands in `lawyerlabs/linchpin-libs` as its own PR, then a pin move here. Depends on the rule 8 loopback exception (lawyerlabs/linchpin-libs#27); the HTTP dependency must pass the licence allowlist and be recorded in `ATTRIBUTION.md` and `NOTICE`.

**Acceptance criteria:**
- [ ] Accepts only literal loopback IPs (no host names); ignores proxies; refuses redirects; finite timeouts.
- [ ] Parses tool calls and final replies; incomplete finish reasons are errors, not answers.
- [ ] Provider and host error text is never echoed to the caller.

**Verification:** tests against a local mock server, including a redirect and a non-loopback endpoint.
**Dependencies:** lawyerlabs/linchpin-libs#27. **Scope:** M.

### Task 4: Agent loop with guard on every turn

**Description:** Bounded tool loop that runs the guard before the first call and before every tool follow-up call.

**Acceptance criteria:**
- [ ] ≤4 tool rounds, ≤8 calls per round; at the limit, one final tool-less call with the limit prompt and an appended honesty note.
- [ ] Tool output is sent as `Role::Tool`; a guard refusal on a follow-up turn stops the loop with a truthful refusal and no model call.
- [ ] Unknown tool names and malformed arguments become tool errors, not panics.

**Verification:** ported intents of `agent_test.go` and `tool_results_test.go` using a mock provider and a stub tool.
**Dependencies:** Tasks 2, 3. **Scope:** M.

### Task 5: Streaming

**Description:** Stream deltas, then `done` or `error`. The returned final reply is authoritative over streamed fragments.

**Acceptance criteria:**
- [ ] Event order is deltas, then exactly one terminal event.
- [ ] Final text equals the authoritative reply even when fragments differ.
- [ ] Mid-stream failure emits `error` and no `done`.

**Verification:** ported intent of `stream_test.go` against the mock server.
**Dependencies:** Task 4. **Scope:** S–M.

### Checkpoint: Phase 1
- [ ] Workspace fmt, Clippy and tests pass on Linux and Windows CI.
- [ ] Every Go acceptance intent in spec §4 maps to a Rust test or a recorded reason it does not apply.
- [ ] Review before Phase 2.

## Phase 2: Document tools (spec M2)

### Task 6: Read-only document search tool

**Description:** One tool that searches text already produced by the `doc-convert` pipeline under an operator-configured root.

**Acceptance criteria:**
- [ ] Read-only; paths outside the root and symlink escapes are refused.
- [ ] Results are bounded in count and size and carry source provenance and the unredacted/approximate labels from conversion.
- [ ] No document text in logs.

**Verification:** synthetic corpus tests, including out-of-root and oversized results.
**Dependencies:** Task 4. **Scope:** M.

## Phase 3: Entry points (spec M3)

### Task 7: CLI and local history

**Description:** `apps/assistant-cli` calls the core crate. History is local, per user, deletable and never sent off the machine.

**Acceptance criteria:**
- [ ] AI off: history readable, no model call, truthful message.
- [ ] Delete removes the conversation and only that conversation.
- [ ] stdout carries the reply; diagnostics go to stderr.

**Verification:** CLI integration test with the mock server; manual synthetic run against the M0 model.
**Dependencies:** Tasks 5, 6; Task 1 for the manual run. **Scope:** M.

**Ship rule (owner, 2026-12-20):** the CLI may ship before the ADR 0004/0006 amendment, for synthetic input only.

### Task 8: Staff web workspace panel

**Description:** Panel on the staff web workspace using the same core. Shape follows the chat surface spec.
**Dependencies:** Task 7; PR #95 merged. **Scope:** split after #95 lands.

## Phase 4: Entitlement (spec M4)

### Task 9: Truthful unavailable state, then receipt check

**Description:** Ship a truthful "unavailable" state now; add the module receipt check when ADR 0019 is approved.
**Dependencies:** Task 7; ADR 0019 for the receipt part. **Scope:** S.

## Parallel work

- Task 1 runs alongside Tasks 2–3.
- Task 6 can start once Task 4's tool trait is merged.
- Tasks 3 and 4 share the message types from Task 2; land Task 2 first.

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| `glimmer-multi` does not call tools reliably | High | Task 1 first; fall back to a no-tool Q&A slice if it fails |
| Provider client drifts from `craft-ai` | Low | Record the source revision in the crate's attribution; upstream to craft-libs later if useful |
| Prompt injection through tool results | High | Guard on every follow-up turn with `Role::Tool`; injection cases in Task 1 corpus and Task 4 tests |
| Exhaustive `Role` matches in consumers | Low | New code handles `Role::Tool` explicitly |

## Decisions

1. Model: `glimmer-multi`.
2. Reference hardware: the current development machine (see Task 1).
3. The CLI ships before the ADR 0004/0006 amendment, synthetic input only.
4. Provider client: a `craft-ai`-modelled crate in `lawyerlabs/linchpin-libs`.
