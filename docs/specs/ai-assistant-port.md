# Tech spec: porting the Go AI assistant to `linchpin-client`

**Note (2026-12-26):** A first slice (`answer-from-sources`) is now merged
(`ee/crates/assistant`, `services/app`). It does not port the whole Go assistant.

Status: **Proposed — design only, no code ported.** Date: 2026-12-20.
Source of truth (reviewed 2026-12-20): `lawyerlabs/linchpin`
`internal/ai/` and `ee/assistant/` (ADR-012, Accepted), plus the paid
module `lawyerlabs/linchpin-ai-core`. Target: `lawyerlabs/linchpin-client`.

## 1. What exists in Go (reviewed)

The assistant is a working Go implementation, split in two:

- **`internal/ai/`** (core, free): a thin stdlib-only OpenAI-compatible
  HTTP client (`client.go`, `openrouter.go`), an agent loop (`agent.go`)
  with bounded tool rounds, request validation (`request.go`), profiles
  (`profiles.go`: `matter`, `guide`, `feedback`), tools (`tools.go`,
  `tool_results.go`), streaming deltas, and a history repository.
- **`ee/assistant/`** (paid module, ADR-012): the `assistant` module
  registered through `pkg/moduleapi` — `POST /chat` (SSE or JSON), saved
  conversations (`GET/DELETE /conversations`), matter/feedback agents,
  draft generation, finance context. Gated on `view_reports` permission,
  the `ai_enabled` workspace switch (403 before any provider call), and
  the licensing gate (404 when not entitled).

Behavioural facts that must be preserved in any port:

| Aspect | Go behaviour |
|---|---|
| Request limits | 256 KiB request, ≤20 history messages, ≤8,000 runes per message, ≤5 attachments |
| History replay | Only `user`/`assistant` turns; system/tool messages are server-authored; no tool fields or attachments in replayed history |
| Agent loop | ≤4 tool rounds; ≤8 tool calls per round; final tool-less call with a "tool limit reached" prompt; honesty note appended when the limit is hit |
| Tools | `navigate`, `search_matters`, `get_matter`, read-only `list_matter_tasks`, `list_my_deadlines`, `get_task` |
| Tool results | Treated as data, never instructions (prompt-level rule) |
| Streaming | SSE `delta` then `done`/`error`; returned reply text is authoritative over streamed fragments |
| Off switch | `ai_enabled = false` → 403 before any provider call; one server-side check owns the rule |
| History | Saved conversations in Postgres (`chat_conversations`, `chat_turns`), scoped to the module's agents; delete never touches Guide/core conversations |
| Error hygiene | Host/provider text never echoed; sentinel errors map to 404/400/403/503 |

## 2. What does not port

- **The provider default.** Go defaults to OpenRouter (cloud). The
  confirmed intent for this repo is firm-hosted, local-only, no cloud in
  v1. The port must invert the default: a local OpenAI-compatible
  endpoint only; a cloud route is a later, separately gated decision.
- **`pkg/moduleapi` and the Go host.** The module registration, host
  services and Postgres migrations have no Rust equivalent. The client
  has no server process to register into; the assistant becomes a local
  service the apps call, or an in-process crate behind an app command.
- **The Svelte panel.** The client UI is egui/Rust (Sign, Share) plus
  the staff web workspace. The panel is re-implemented, not ported.
- **Matter tools as-is.** `search_matters` etc. read core matter data
  over the host. The client has no matter store; tools must be re-scoped
  to what the client can actually answer (local documents via the
  doc-convert/OCR pipeline, or a core HTTP API if one is exposed).
- **Licensing gate shape.** The Go gate is a host entitlement check
  (404 when not entitled). The client uses per-module receipts (ADR
  0019, proposed); the port waits on that, or uses a truthful
  "unavailable" state until then.

## 3. Target design in `linchpin-client`

- **Connection/consent model:** build on `craft-ai-core` (pinned
  craft-libs rev) — connections, models, capabilities, roles, consent.
  No new data model.
- **Guard:** every request passes the fail-closed pipeline in
  `lawyerlabs/linchpin-libs` (`crates/linchpin-guard`, on `main`,
  pinned in the Client at `4c64d03`) before any model call, including
  tool follow-up turns. Tool output enters as `Role::Tool` messages.
  Stage error → refuse. This replaces
  the Go prompt-level "tool results are data" rule with an enforced
  boundary, plus the existing request validation (limits, history
  shape) ported as a first stage.
- **Assistant core (Rust):** a new crate under `ee/` (Linchpin-owned,
  `ee/LICENSE`) implementing the agent loop, tool registry and
  streaming — mirroring `internal/ai` + `ee/assistant` behaviour in
  §1, with the provider client pointed only at a local endpoint.
  Reusable, policy-free pieces (message types, validation, tool-call
  wire types) go in `linchpin-libs` if they are genuinely shared.
- **Tools:** v1 ships only tools the client can answer locally:
  document search over converted/OCR'd text (ADR 0020 pipeline) and
  navigation within the app. Matter/task tools port only when a core
  API exposes them with the same read-only, permission-checked shape.
- **History:** local-only store on the machine (no Postgres). Saved
  conversations are per-user, deletable, and never leave the machine.
  Retention follows the firm's `ai_enabled` equivalent: when AI is
  off, history is kept but no calls are made.
- **Entry points:** an app command first (CLI, like `convert-cli`),
  then the staff web workspace panel. MCP exposure only after ADR 0010
  admission is implemented.

## 4. Porting rules

- **Behaviour, not code.** The Go source is first-party LawyerLabs
  code, but it is not in this public repo and its `ee/` boundary is
  governed by `ee/LICENSE`. Port by re-implementing the behaviour in
  §1 from this spec; record provenance in the porting PR. Do not copy
  Go source verbatim into Rust.
- **Tests port with the behaviour.** The Go suites
  (`agent_test.go`, `client_test.go`, `tool_results_test.go`,
  `stream_test.go`, module tests) become the acceptance checklist:
  each test's intent gets a Rust equivalent, including the
  invalid-request, tool-limit and streaming-authority cases.
- **No placeholder success.** Denied, unavailable or off-switch states
  report truthfully, as ADR 0004/0010 require.

## 5. Milestones

1. **M0 — Provider decision.** Local model runtime: which model,
   provisioning, hardware floor. Measure first, then thresholds.
   (Blocks everything; the Go default does not transfer.)
2. **M1 — Assistant core crate.** Agent loop, validation stage,
   guard integration, local provider client, streaming. Tests ported
   from the Go suites.
3. **M2 — Document tools.** Search over converted/OCR'd text; read-only.
4. **M3 — Entry point.** CLI command, then staff web panel. History
   store local-only.
5. **M4 — Entitlement.** `chat`/`assistant` module receipt per ADR 0019;
   until then, truthful unavailable state.

## 6. Decision

- **Port the behaviour, not the code**, into a Rust assistant core in
  `ee/`, guarded by `linchpin-guard`, with `craft-ai-core` for the
  connection model and local-only history.
- **Do not** import `linchpin-ai-core` or the Go `ee/assistant` as a
  dependency (private Go module, host-bound, cloud-shaped).
- **Do not** ship the assistant until M0 and the ADR 0004/0006
  redacted-only amendment land.
