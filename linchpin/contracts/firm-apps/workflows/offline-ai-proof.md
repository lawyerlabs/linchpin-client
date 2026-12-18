# Offline AI compatibility proof: rewrite a Docs selection

Proposed for #78; not implemented. Follow the [shared AI API ADR](../../../../docs/adr/linchpin-dev/0004-shared-ai-workflow-api.md) and the [provisional Word Assistant policy](../../../../docs/adr/linchpin-dev/0006-word-assistant-policy.md). Use synthetic approved-template Body text and a recording fake of the [existing AI service](../../../../ee/services/ai-workflows/README.md), not a provider or a live document. This does not change #18/#19 or qualify desktop authentication.

## Scoped adapter

1. `GET /v1/workflows/rewrite-selection/descriptor` supplies the approved provider/route label and opaque policy revision. Configure the service and caller credentials outside the package; provider credentials stay in the relay. Missing or stale policy does not authorize a rewrite.
2. The labeled rewrite action shows the exact eligible selection, typed goal and effective destination before the user invokes it. The host alone identifies the original window, document instance, edit revision, anchors and exact text. None of those identifiers or the rest of the document cross the service boundary.
3. `POST /v1/workflows/rewrite-selection/runs` sends only `policy_revision` and `input` (`text`, `goal`). Accept the typed `result.suggested_text`, not UI, commands or an edit. A stale policy response is a refusal; do not retry, fall back to another route or silently use the newest descriptor.
4. The host rechecks scope, active authorization and source eligibility on reply and again on explicit Apply. Reject or stale makes no edit; Apply is one undoable edit to the verified selection, not a save. Keep content only in memory for review; close, reject and completion clear it.

## Evidence to collect

| Given / action | Observable result |
|---|---|
| Open the panel or change selection without invoking Rewrite | No run and no content transfer. Descriptor lookup carries no document data. |
| Select Raw, unknown, mixed, whole-document or read-only text; invoke from PDF/Print without the Body capability | No run and no document edit. |
| Invoke Rewrite on approved Body text with a current descriptor | One run with only exact text, typed goal and shown revision. A returned suggestion does not edit or save. |
| Change policy after showing the route, or return `stale_policy` from the service | No provider call under the stale authorization, no automatic retry or fallback, no edit. |
| Edit elsewhere in the source, switch to another window, close/reopen the same path, or revoke permission before Apply | A result never lands in a different document. Any edit, reopened instance or revoked permission invalidates Apply; merely switching focus never retargets a suggestion. |
| Apply a valid suggestion, or instead Reject | Apply changes only the verified range in one undo step; Reject changes nothing. Neither saves automatically. |

Reuse the same instance/lifecycle test harness as the [Sign proof](offline-sign-proof.md), with a separate fake and no Sign capabilities exposed to AI. Passing this proof does not establish Body classification for arbitrary DOCX, live routing or collection/retention guarantees.
