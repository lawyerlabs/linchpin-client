# Assistant core M1

Date: 2026-12-20. Branch: `feat/assistant-core`.

## What landed

New `ee/crates/assistant` crate (`linchpin-assistant`), added to the root
workspace:

- `request`: `ChatRequest`/`Turn` types (replayed history is user/assistant
  only) with validation — serialized request ≤ 256 KiB, ≤ 20 history turns,
  ≤ 8,000 Unicode scalar values per message, non-empty message — returning
  stable, content-free error codes.
- `provider`: `ChatProvider` trait, one call per model round, with a delta
  sink; errors carry a kind only (Unavailable, BadResponse, Timeout,
  TooLarge).
- `openai`: `LocalOpenAiClient`, a synchronous `ureq` client for
  `POST {base}/v1/chat/completions` with `stream: true`. The constructor
  refuses non-loopback endpoints (via `craft-ai-core`'s `Endpoint`) before
  any I/O. SSE `data:` lines are parsed, deltas streamed, tool-call
  fragments reassembled by index, and the total response capped. Error
  bodies are never read into errors.
- `agent`: `Assistant` runs the bounded loop — at most 4 tool rounds,
  at most 8 tool calls executed per round (excess calls get a fixed error
  result), a final tool-less call with a tool-limit instruction and an
  honesty note when the limit is hit. Every provider call, including tool
  follow-ups and the final call, passes through the caller-supplied
  `linchpin-guard` pipeline; tool results enter it as `Role::Tool`, a
  block or a shape change fails closed with zero further provider calls,
  and rewritten text is sent back by position.
- `tools`: `Tool` trait and registry; no product tools in M1.

Tests live in one integration binary, `ee/crates/assistant/tests/it/main.rs`,
porting the intent of the Go suites: invalid requests, guard blocking and
fail-closed behaviour, follow-up guarding, rewriting, shape-change refusal,
tool limits and the per-round cap, streaming authority, and client
loopback/SSE/error mapping.

## Out of scope

Product tools (M2), history store, attachments, CLI/web entry point,
the `ai_enabled` off switch and Auth admission (M3), entitlement (M4),
any cloud route, and model choice. No cloud default is shipped; the
model id is caller config.

## Gating

M0 (provider/model decision) is still undecided, so this crate must not
be wired into a runtime entry point yet. The Go source was used only as
behaviour reference; the Rust implementation is written independently.
