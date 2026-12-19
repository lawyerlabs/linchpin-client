# Intent: Linchpin chat surface

Confirmed with the operator 2026-12-19 (interview-me). This records intent
only; specs, ADRs and plans are downstream.

## What is wanted

- **Outcome:** A chat surface inside Linchpin for firm staff: document Q&A
  and generation (drafts, summaries, letters) grounded in firm documents.
- **User:** Firm staff.
- **Why now:** Staff need AI help on client documents without sending
  content to a third-party cloud model.
- **Success:** Q&A answers grounded in firm files; generated output is a
  reviewable draft the staff member edits and saves themselves — nothing
  auto-written into a matter or document.
- **Constraint:** Firm-hosted local model only; no cloud in v1. Document
  content never leaves firm infrastructure; the licensing service is the
  sole exception and sees licence data only.
- **Out of scope:** Cloud providers (even after redaction), auto-saving or
  auto-filing generated text, the OCR/redaction pipeline as a separate
  product (this chat consumes redacted/OCR'd text when those exist).

## Related decisions

- ADR 0004 (named AI workflows, firm-approved provider, no fallback,
  zero provider calls on rejection) and ADR 0006 (Word Assistant policy)
  remain the governing policy. The "redacted-only, firm-hosted, vault"
  gating decision belongs in an ADR 0004/0006 amendment, not in a crate
  choice.
- OCR first, firm-hosted for both OCR and redaction. Structured
  extraction is firm-admin-dictated and likely `ee/`; human review before
  extracted fields are usable. Two gates: scanned PDFs, then standalone
  images. Measure first, then set thresholds.
- Identity vocabulary (accepted occurrence, replacement group,
  abstention, document role) comes from `layer-convertdoc` in
  `lawyerlabs/shared`. Provider/model registry contract is adapted from
  `llm-config` (fallback eligibility inverted: no fallback).

## Crate evaluation (2026-12-19)

- **guardrail-rs** (Mattral, dual MIT OR Apache-2.0): a Rust LLM security
  proxy with prompt-injection pattern rules and regex PII replacement.
  Honest about limits (2% injection recall on a public set). Rejected as
  a dependency: not from `storytold` or `lawyerlabs/linchpin-libs`
  (AGENTS.md rule 10); cloud-upstream shaped; fails open by default;
  lossy replacement with no reversible vault; no document/indirect
  injection handling; optional classifiers need `ort`, conflicting with
  the pure-Rust `tract-onnx` decision. Use as reference only — steal the
  stage-trait shape and eval methodology.
- **llm-pii-redact** (MIT, 0.1.0): regex + Luhn placeholders with a
  restore map. Behaviour reference for placeholder/restore design only;
  detection is the easy 20% and misses names/dates/amounts.
- **redact-secret** (MIT, beta): secret/credential scanning. Take for
  log/config hygiene; not legal PII.
- **redacter** (Apache-2.0): CLI, not a library; NER/GLiNER heavyweight;
  OCR claim unverified. Does not fit.
- **Lumo Code** (Proton, GPLv3): unbuildable from source (unpublished
  internal crypto crates); rule 23 forbids reading GPL source. No
  dependency, no vendoring, no copied code. Privacy Mode is a conceptual
  precedent only (mask before leaving the machine).

## Fit per AGENTS.md

- Chat connection/consent model: build on `craft-ai-core` (craft-libs,
  pinned rev `21804e1e`).
- Reusable, Linchpin-owned guard pipeline (if any): `lawyerlabs/linchpin-libs`
  (MIT OR Apache-2.0, one `rev`, no app-specific policy, no `ee/` code).
- Firm policy, vault, redaction: `ee/services/`.
- `~/sites/shared` (Node/Go monorepo) is not a home for Rust guard code;
  its `layer-convertdoc` and `llm-config` are vocabulary/contract sources.

## Clean-room note

Inspirations may inform design; code from guardrail-rs, llm-pii-redact,
redacter, redact-secret or Lumo Code MUST NOT be copied into
`linchpin-libs` or any other crate (AGENTS.md rule 23). Implementations
there must be Linchpin-written, with provenance recorded.
