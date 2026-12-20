# AI surface

Status: Proposed. Last updated 2026-12-20.

## What a customer can do

- **Ask questions about firm documents.** Staff can ask questions and get
  answers grounded in the firm's own documents, with the source shown.
- **Draft from firm documents.** Staff can generate drafts, summaries and
  letters from firm documents. Every generated text is a reviewable draft
  the staff member edits and saves themselves — nothing is written into a
  matter or document automatically.
- **Use it without sending documents away.** The AI runs on firm-hosted,
  local-only infrastructure. Document content never leaves the firm's
  infrastructure, and no cloud model is used.

## Limits

- **Nothing is built yet.** This page records intent only. There is no
  chat surface, no local model runtime and no guard pipeline in the
  product.
- **Generated text needs checking.** Drafts and answers are suggestions
  grounded in firm documents, not verified facts. Staff must review
  before relying on them.
- **No cloud, even after redaction.** Cloud providers are out of scope
  for this feature.
- **Document content stays inside the firm.** The licensing service is
  the sole exception, and it sees licence data only.

## Records

- Intent: [chat-surface](../intent/chat-surface.md)
- ADR: [0004 Shared AI workflow API](../adr/linchpin/0004-shared-ai-workflow-api.md),
  [0006 Word Assistant policy](../adr/linchpin/0006-word-assistant-policy.md)
  (an amendment covering firm-hosted, redacted-only input is still
  needed)
- Spec: [ontology-anything evaluation](../specs/ontology-anything-evaluation.md)
  (structured-extraction design reference for grounding)
- Plan: none yet
- Progress: none yet
- Code: guard pipeline skeleton `crates/linchpin-guard` in
  `lawyerlabs/linchpin-libs` (on its `dev` branch); the `ee/services/ai-workflows/`
  Go service is a test fixture only, not a production service.

## Next

1. Write the ADR 0004/0006 amendment: firm-hosted, redacted-only input,
   reversible mapping kept server-side in the vault.
2. Decide the local model runtime (which model, provisioning, hardware
   floor) — measure first, then set thresholds.
3. Build the fail-closed guard pipeline and chat entry point.
4. Add a `chat` module receipt under per-module entitlements.
