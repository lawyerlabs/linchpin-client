# Contract: `answer-from-sources` (staff assistant, v1)

Status: **Proposed — for frontend review.** Date: 2026-12-20.
Implements the first slice of the [staff chat surface spec](chat-surface.md)
(PR #95, approved by the owner as the source of truth on 2026-12-20). It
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
  (`exact_origin` in `services/app/src/router.rs`).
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
  "policy_revision": "p12",
  "model_label": "glimmer-multi (firm server)",
  "processing_host_label": "Firm processing host",
  "limits": {"max_sources": 10, "max_question_chars": 8000},
  "sources": [
    {"id": "doc_7f3a", "title": "Lease draft v3.pdf", "usable": true,
     "notices": ["unredacted", "ocr_approximate"],
     "skipped_pages": [4]},
    {"id": "doc_91c2", "title": "Notes.docx", "usable": false,
     "reason": "source_denied"}
  ]
}
```

- `model_label` and `processing_host_label` come from authenticated firm
  configuration. Show them, and the source list, before the user sends.
- `policy_revision` binds what the user saw. Send it back with the run.
  If configuration or access changes, the run fails with `policy_stale`
  and the UI must preflight again.
- `notices` and `skipped_pages` come from the conversion pipeline. The UI
  shows them before sending and again with the answer. Notice codes:
  `unredacted`, `ocr_approximate`, `conversion_incomplete`.
- `usable: false` sources carry a `reason` code from the table below and
  must not be sent.
- If the feature is not available at all, preflight returns an error
  response (below) with `ai_off`, `not_entitled` or `denied`.

## 2. Run — send the question and stream the answer

`POST /app/assistant/api/runs`

```json
{"policy_revision": "p12",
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
- `support`: `supported` (at least one valid citation), `unsupported`
  (no valid citation; the model said the sources do not answer the
  question, or it cited nothing), or `partial` (some citations were
  invalid and removed). The UI must show `unsupported` and `partial`
  plainly; never present them as a sourced answer.
- `citations` only name sources sent in this run. `pages` is present when
  the conversion pipeline gives page provenance.
- `removed_citations` counts citation markers the model invented for
  sources that were not sent. The service strips them from `answer`.

`error` (terminal event during the stream):

```json
{"reason": "model_unavailable"}
```

Cancellation: the UI cancels by aborting the request. The service stops
the model call. A cancelled run never produces `done`.

## 3. Error response (before the stream starts)

Status code plus body `{"reason": "<code>"}`. No other content.

| Reason | HTTP | When | Model called? | Suggested UI state |
|---|---|---|---|---|
| `ai_off` | 403 | The firm switched AI off | No | Feature off; ask an admin |
| `not_entitled` | 404 | The firm has no assistant entitlement | No | Feature unavailable |
| `denied` | 403 | This user may not use the assistant | No | No permission |
| `source_denied` | 403 | A selected source is not readable by this user | No | Remove the source |
| `source_changed` | 409 | A source changed after preflight | No | Preflight again |
| `policy_stale` | 409 | `policy_revision` is out of date | No | Preflight again |
| `invalid_request` | 400 | Bad fields, too many sources, question too long or empty | No | Fix the input |
| `guard_refused` | 422 | The firm's guard policy refused the request | No | Explain the refusal; no retry advice |
| `too_large` | 413 | Selected sources exceed the processing limit | No | Select fewer or smaller sources |
| `model_unavailable` | 503 | The approved local model cannot be reached | Maybe | Try later; no other route is used |
| `timeout` | 504 | The model did not answer in time | Yes | Try later or narrow the question |
| `busy` | 429 | The service is at its concurrency limit | No | Try again shortly |
| `internal` | 500 | Any other failure | Unknown | Generic failure |

The same codes appear in a terminal `error` event when the failure
happens after streaming starts (for example `model_unavailable`,
`timeout`, `source_changed`), plus `cancelled`.

Every reason except `model_unavailable`, `timeout` and `internal`
guarantees zero model calls. No reason ever triggers a fallback to
another model or route.

## 4. Mock service (B2)

A mock implements this contract exactly, with synthetic sources only, so
the frontend can build every state before the real service exists. It
selects a scenario from the question text:

- `mock:error:<reason>` returns that reason (before the stream for the
  pre-stream codes, as a terminal event for the others).
- `mock:unsupported`, `mock:partial` return those `support` values.
- `mock:slow` streams slowly, for cancellation.
- Any other question returns a supported answer with citations.

The mock's location and start command are added here when B2 lands.

## Limits and values

`max_sources` 10 and `max_question_chars` 8,000 are initial values. The
question limit matches the Go assistant's per-message limit. Both, the
source-size limit behind `too_large`, the model timeout and the
concurrency limit need owner review before release (chat surface spec,
"Decisions before implementation or release").

## Not in this contract

Saved history, follow-up questions that replay earlier turns, tools,
attachments other than selected sources, matter data, MCP exposure and
entitlement receipts (ADR 0019). Each needs its own contract change.
