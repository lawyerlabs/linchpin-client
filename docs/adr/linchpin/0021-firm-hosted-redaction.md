# ADR 0021: Firm-hosted redaction as an enterprise module

**Status:** Proposed. Not implemented.

**Date:** 2026-12-18

Builds on [ADR 0015](0015-firm-container-stack.md) and
[ADR 0016](0016-annual-licensing.md). Depends on ADR 0019
"Per-module entitlements" (accepted 2026-12-20) and Proposed ADR 0020 "Local document conversion".
Proposes an amendment to [ADR 0004](0004-shared-ai-workflow-api.md) and
[ADR 0006](0006-word-assistant-policy.md). See the [ADR index](INDEX.md).

## Context

ADR 0004 and ADR 0006 defer automated redaction and anonymization. They forbid
describing submitted text as anonymized. Users still want to remove obvious
identifiers before text reaches an AI provider through `ai-workflows`.

A redaction engine must read unredacted text to find identifiers. Where it runs
decides who sees the original. ADR 0015 already has firms run a container stack
on infrastructure they control. `ee/LICENSE` section 6 lets a firm run an
unmodified official `ee/` image on its own infrastructure while a LawyerLabs
receipt enables the module. Section 8 voids that grant if the licence check is
removed or bypassed.

ADR 0016 issues one receipt for the whole deployment. ADR 0019
replaces that with one receipt per module (`has_module`). Proposed ADR 0020 would let the
free `crates/doc-convert` crate turn documents into markdown locally. That
markdown is unredacted.

Share already enforces a Free allowance on the server and returns
`allowance_exceeded` (HTTP 429) when it is used up
(`ee/services/share/src/store/shares.rs`; the 429 mapping is in
`crates/share-workflow/src/wire.rs`). Redaction can reuse that
pattern.

## Decision

1. Redaction is an enterprise module: `ee/services/redaction`, written in Rust
   as our own code, under `ee/LICENSE`.
2. The service is firm-hosted only. LawyerLabs never hosts it. It runs as a new
   service in the firm container stack (ADR 0015). A solo lawyer runs the same
   official image on their own machine through firm Setup (`ee/LICENSE` 6(b)).
3. LawyerLabs' only remote role is the licensing service. It sees licence data,
   never documents, detections, token maps or redacted output.
4. The client converts locally (ADR 0020) and sends markdown to the firm
   redaction service. The service returns detections. The client shows a review
   UI where the user confirms or rejects each detection. The service then
   produces the redacted result. Only that result may go to `ai-workflows`.
5. v1 detection is self-contained: fixed patterns (SIN, email, phone, postal
   code, account numbers, dates) on every tier, plus firm name lists on
   Enterprise. No Presidio or Python in
   v1. ML name detection (for example a local ONNX model) is a later decision.
6. v1 misses any name that is not on a firm list. It is pattern- and list-based
   and is not complete. The product must never call its output anonymized.
   Pseudonymisation is not anonymisation. The review step and the report must
   say this.
7. Usage is counted as documents per month on the server, not files per
   request, because requests can be looped. Free exceeding the allowance gets
   `allowance_exceeded` (429), as Share does.
8. Pseudonymise mode replaces values with conspicuous reserved tokens such as
   `⟦PSEUDO:PERSON:7K4M2Q⟧`. IDs are random, not derived from the value. The
   token map stays in a server-side vault owned by the redaction service. It is
   never sent to the model, the browser or `ai-workflows`. `ai-workflows` sees
   only tokens. Names are restored only by the redaction service, after the AI
   result returns to it; malformed or unknown tokens are rejected, not guessed.
   Redact mode destroys the map. (Behaviour adapted, clean room, from lawtrepreneur/tool-parse
   ADR-008; no code copied.)
9. Logs never contain document text, token maps or restored values.
10. Tiers are gated by the per-module receipt from ADR 0019. ADR 0019 is
    accepted; its implementation and receipt issuance are prerequisites for
    building this module, not for this ADR.
11. If accepted, this ADR would amend ADR 0004 and ADR 0006 only to allow
    reviewed, firm-hosted redaction output as an input to `ai-workflows`. Their
    ban on calling text anonymized stays. Their other rules (no whole-document
    upload for `rewrite-selection`, informed per-request action) stay. ADR 0004
    and ADR 0006 remain fully in force until an amendment is accepted.

## Data flow

```
 Client device                 Firm infrastructure            LawyerLabs
 ─────────────                 ───────────────────            ──────────
 file ─► doc-convert ─► md ──► redaction service ◄── receipt ── licensing
                               (detect; vault)                (licence data only)
 review UI ◄── detections ──┘
 confirm/reject ───────────►  redacted result (tokens only)
                                   │
                                   ▼
                              ai-workflows ─► approved model
                                   │ (tokens only; no vault access)
                                   ▼
                              redaction service
                                   │ (pseudonymise: restore from vault)
 user ◄────────────────────────────┘
```

## Tiers

| Capability | Free (ee image, free receipt) | Enterprise |
|---|---|---|
| Documents | 5 per month, counted on server | Unlimited |
| Input | Single file | Single file, batch, folder |
| Detection | Fixed patterns | Fixed patterns, client/party name lists, custom rules |
| Review step | Yes | Yes |
| Redaction report | Yes | Yes |
| Pseudonymise with vault | No | Yes |
| Audit trail | No | Yes |
| Retention policy | No | Yes |

## Invariants

- Unredacted text leaves the client only to the firm's own redaction service.
- Nothing reaches `ai-workflows` from this path unless the user reviewed it.
- The token map never leaves the redaction service's vault; `ai-workflows`
  never reads it. Redact mode keeps no map.
- Logs hold no document text, token maps or restored values.
- No UI, report or API field calls output anonymized.
- The allowance is enforced on the server, never only in the client.
- Without a valid receipt the module refuses work with a truthful state.

## Acceptance checks (synthetic fixtures only)

- Synthetic text with each fixed pattern yields one detection per value.
- A synthetic name on the firm list is detected; one not on the list is not, and
  the report says names off the list may remain.
- A rejected detection stays in the output; a confirmed one does not.
- The 6th Free document in a month returns 429 `allowance_exceeded`, including
  when sent as separate requests.
- Pseudonymise: model input holds only tokens; browser responses hold no map;
  restored output matches the synthetic original names.
- Redact mode: no map remains after the request.
- Log capture during all checks contains no fixture text or token values.
- Without the module in the receipt, the service refuses work.

## Alternatives rejected

- **Client-side redaction engine:** the client is open code, so a licence check
  there could be removed. It also cannot hold a server-side vault.
- **LawyerLabs-hosted service:** originals would leave the firm. That breaks
  the boundary in decision 3.
- **tool-parse/Presidio container:** non-Rust, owned by another organisation,
  and adds a Python stack. Kept as a possible later option for detection.

## Consequences

- The firm stack gains one service and its storage for the vault and counters.
- Users get a reviewed, firm-controlled path to send less identifying text.
- Detection quality is limited and must be stated plainly. Some identifiers
  will be missed.
- Build waits on ADR 0019 implementation. The ADR 0004/0006 amendment
  needs its own acceptance.

## Open questions

- Vault lifetime and TTL for pseudonymise maps.
- Encryption at rest for the vault and any stored drafts.
- When and how to add ML name detection, and which local model.
- Exact amendment wording for ADR 0004 and ADR 0006.
