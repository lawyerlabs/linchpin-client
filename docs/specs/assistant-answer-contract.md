# Contract: `answer-from-sources` (staff assistant, v1)

**Note (2026-12-26):** [PR #95](https://github.com/lawyerlabs/linchpin-client/pull/95) is merged.
The mock and a loopback mode of this contract are in `services/app`. Both are off by
default. No screen exists.

Status: **Proposed — for frontend review.** Date: 2026-12-20.
Implements the first slice of the staff chat surface spec
(https://github.com/lawyerlabs/linchpin-client/pull/95, approved by the
owner as the source of truth on 2026-12-20, not yet merged; this contract
depends on #95 landing and must be re-checked against its final text). It
follows the named-workflow pattern of
[ADR 0004](../adr/linchpin/0004-shared-ai-workflow-api.md). The backend owns
this contract; the frontend owns every screen that uses it. Change it only
through a PR that the frontend owner reviews.

## Scope of v1

- One named workflow, `answer-from-sources`, version 1: a signed-in staff
  member selects documents, asks one question, and receives a draft answer
  with citations.
- No tools chosen by the model, no saved conversation history, no
  automatic save or write, no CLI product, no cloud model, no fallback route.
- Every request is independent. The service keeps the question, sources
  and answer only for the life of the request.

## Transport and protection

- Base path: `/app/assistant/api/`, on the authenticated staff origin
  served by `services/app`.
- Every call needs a valid staff session. `POST` calls need exactly one
  same-origin `Origin` header, as the existing Sign and Share APIs do
  (`exact_origin` in `services/app/src/router.rs`). Assistant routes
  normalize every failure — session, origin, and upstream — to this
  contract's `{"reason": ...}` body (never the `{"error": ...}` shape
  other routes use), so the frontend has one parser. Expired session:
  `session_expired` (401). Bad origin: `forbidden_origin` (403).
- The browser never sends a provider endpoint, model id, system
  instruction, tool, firm id or user id. The service rejects any field
  that this contract does not define with `invalid_request`.
- All user-facing text comes from the frontend through the translation
  system. The service returns codes, never sentences for display.

## 1. Preflight — what the user must see before sending

`POST /app/assistant/api/preflight`

```json
{"source_ids": ["doc_7f3a", "doc_91c2"]}
```

`200 OK`

```json
{
  "workflow": "answer-from-sources",
  "workflow_version": 1,
  "preflight_token": "opaque, single purpose",
  "policy_revision": "p12",
  "model_label": "sample-model",
  "processing_host_label": "Firm processing host",
  "limits": {"max_sources": 10, "max_question_chars": 8000},
  "sources": [
    {"id": "doc_7f3a", "title": "Lease draft v3.pdf", "usable": true,
     "notices": ["unredacted", "ocr_approximate"],
     "skipped_pages": [4]},
    {"id": "doc_91c2", "usable": false,
     "reason": "source_denied"}
  ]
}
```

- `model_label` and `processing_host_label` come from authenticated firm
  configuration. Show them, and the source list, before the user sends.
- `preflight_token` binds the run to what the user saw: the user and
  session, the ordered `source_ids`, the resolved version of each
  source, the route, and `policy_revision`. The run must send the
  token back; the server verifies the binding itself and rejects a
  token that does not match the run's `source_ids` or `policy_revision`.
  Tokens expire 15 minutes after issue; an expired or unknown token
  fails with `preflight_expired` and the UI must preflight again.
  A source whose version changed since preflight fails with
  `source_changed`; a configuration or access change fails with
  `policy_stale`. Both require a fresh preflight — the browser may not
  change the selection after review without a new preflight.
  **The token is one-use**: it is removed when a run is accepted; a
  later call with the same token fails with `preflight_expired`. A
  refusal before that does not consume the token. So the UI may retry
  the same token after `busy`, and a call by another user or session
  cannot use the token up. `busy` is checked last: a token or source
  that needs a fresh preflight gets its own reason, also when the
  service is at its limit.
- `notices` and `skipped_pages` come from the conversion pipeline. The UI
  shows them before sending and again with the answer. Notice codes:
  `unredacted`, `ocr_approximate`, `conversion_incomplete`.
- `usable: false` sources carry a `reason` code from the table below
  and must not be sent. They never include a title or any other
  metadata: an inaccessible source is identified by opaque id only.
  Unusable reasons include `source_denied`, `source_revoked`,
  `redaction_unavailable`, `ocr_unavailable`, and `unsupported_format`.
- If the feature is not available at all, preflight returns an error
  response (below) with `ai_off`, `not_entitled` or `denied`.

## 2. Run — send the question and stream the answer

`POST /app/assistant/api/runs`

```json
{"preflight_token": "opaque, single purpose",
 "policy_revision": "p12",
 "source_ids": ["doc_7f3a"],
 "question": "When does the lease end?"}
```

On success the response is `200` with `Content-Type: text/event-stream`.
Events, in this order:

1. Zero or more `delta` events: `{"text": "The lease ends on "}`.
   Append them to show progress. They are not the answer.
2. Exactly one terminal event, `done` or `error`. Nothing follows it.

`done`:

```json
{
  "answer": "The lease ends on 31 March 2027 [1].",
  "support": "supported",
  "citations": [{"marker": 1, "source_id": "doc_7f3a", "pages": [2]}],
  "notices": [{"source_id": "doc_7f3a", "codes": ["ocr_approximate"], "skipped_pages": [4]}],
  "removed_citations": 0
}
```

- `answer` is authoritative. Replace the streamed text with it.
- The answer is a **draft**. The UI labels it so and offers copy or save
  only as an explicit user action through an existing authorized flow.
- `support` is a citation-integrity status only: it records whether
  the markers in the answer point at sources that were sent. It does
  **not** prove that a cited source semantically supports the claim.
  `supported` means at least one valid citation and none removed;
  `unsupported` means no valid citation (including when every marker
  was removed); `partial` means at least one valid citation and at
  least one removed. The UI must show `unsupported` and `partial`
  plainly; never present them as a sourced answer.
- `citations` only name sources sent in this run. `pages` is present when
  the conversion pipeline gives page provenance.
- `notices` in `done` carries the full applicable notice set for every
  source sent, exactly as preflight reported it (same codes and
  `skipped_pages`); the UI shows it again with the answer.
- `removed_citations` counts citation markers the model invented for
  sources that were not sent. The service strips them from `answer`.

`error` (terminal event during the stream):

```json
{"reason": "model_unavailable"}
```

Cancellation: the UI cancels by aborting the request. The loopback
service does not stop the model call: the call continues to its end or
time limit, and keeps its place in the concurrency limit until then. Its
result is discarded. A cancelled run never produces `done`. A local abort
is cancellation from the UI's point of view: the UI ignores any event
that arrives after it aborts. `cancelled` as a terminal event is a
server-side outcome only (the server observed the abort before a
terminal event). Transport loss without a terminal event is an error,
never a success: the UI shows a failure state and never presents the
streamed text as an answer.

## 3. Error response (before the stream starts)

Status code plus body `{"reason": "<code>"}`. No other content.

| Reason | HTTP | When | Model called? | Suggested UI state |
|---|---|---|---|---|
| `session_expired` | 401 | The staff session expired | No | Sign in again |
| `forbidden_origin` | 403 | The `Origin` header is not the staff origin | No | Generic failure |
| `ai_off` | 403 | The firm switched AI off | No | Feature off; ask an admin |
| `not_entitled` | 404 | The firm has no assistant entitlement | No, except after a revocation during the call (below) | Feature unavailable |
| `denied` | 403 | This user may not use the assistant | No | No permission |
| `source_denied` | 403 | A selected source is not readable by this user | No | Remove the source |
| `source_revoked` | 403 | Access to a selected source was revoked | No | Remove the source |
| `source_changed` | 409 | A source changed after preflight (pre-call) | No | Preflight again |
| `preflight_expired` | 409 | The preflight token expired or is unknown | No | Preflight again |
| `policy_stale` | 409 | `policy_revision` is out of date (pre-call) | No | Preflight again |
| `redaction_unavailable` | 422 | Redaction could not be established for a source | No | Remove the source |
| `ocr_unavailable` | 422 | OCR is unavailable for a source that needs it | No | Remove the source |
| `unsupported_format` | 422 | A selected source's format is not supported | No | Remove the source |
| `invalid_request` | 400 | Bad fields, too many sources, question too long or empty | No | Fix the input |
| `guard_refused` | 422 | The firm's guard policy refused the request | No | Explain the refusal; no retry advice |
| `too_large` | 413 | Selected sources exceed the processing limit | No | Select fewer or smaller sources |
| `model_unavailable` | 503 | The approved local model cannot be reached | Maybe | Try later; no other route is used |
| `timeout` | 504 | The model did not answer in time | Yes | Try later or narrow the question |
| `busy` | 429 | The service is at its concurrency limit (the token is not consumed; the administrator's model test uses the same places) | No | Try again shortly |
| `internal` | 500 | Any other failure | Unknown | Generic failure |

The same codes appear in a terminal `error` event when the failure
happens after streaming starts, plus `cancelled`. The `Model called?`
column describes pre-call detection. If access or policy is revoked
*after* the model call has started, the service discards the result
and returns the terminal error (`denied`, `source_denied`,
`source_revoked`, `policy_stale`, or `source_changed`); the model was
called in that case, and the answer must not be shown.

The loopback service sends nothing until the model call ends. If the
session or the `chat` grant is gone at that time, it returns
`not_entitled` (404) as an error response, with no `delta` and no
answer. This is the one case where `not_entitled` follows a model call.

Every pre-call reason except `model_unavailable`, `timeout`,
`internal` and the loopback case of `not_entitled` above guarantees
zero model calls. No reason ever triggers a
fallback to another model or route.

## 4. Mock service (B2)

A mock implements this contract exactly, with synthetic sources only, so
the frontend can build every state before the real service exists. It
selects a scenario from the question text:

- `mock:error-pre:<reason>` returns that reason as an error response
  before any stream.
- `mock:error-post:<reason>` streams one delta, then returns that
  reason as a terminal `error` event.
- `mock:unsupported`, `mock:partial` return those `support` values.
- `mock:notice:<code>` returns a supported answer whose `done`
  carries that notice code (`unredacted`, `ocr_approximate`, or
  `conversion_incomplete`).
- `mock:slow` streams slowly, for cancellation.
- Any other question returns a supported answer with citations.

The mock lives in `services/app` (`src/assistant.rs`, `AssistantState::mock`)
behind the same `/app/assistant/api/` routes as the real service. Start it
with `assistant: { "mock": true }` in the `linchpin-app` config. Without an
`assistant` config section the routes fail closed with `not_entitled`.

## Limits and values

`max_sources` 10 and `max_question_chars` 8,000 are initial values.
`max_question_chars` counts Unicode scalar values (not bytes). The
`too_large` limit is the total UTF-8 byte count of the resolved source
texts combined; the request body is capped server-side and an
over-cap body also fails with `too_large`. Both limits, the model
timeout and the concurrency limit need owner review before release
(chat surface spec, "Decisions before implementation or release").

## Not in this contract

Saved history, follow-up questions that replay earlier turns, tools,
attachments other than selected sources, matter data, MCP exposure and
entitlement receipts (ADR 0019). Each needs its own contract change.
