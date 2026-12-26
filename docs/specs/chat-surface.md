# Tech spec: firm-hosted staff chat surface

**Note (2026-12-26):** An `answer-from-sources` API is merged. It is off by default,
uses synthetic sources and has no screen. It is not the full surface described here.

Status: **Proposed; design only.** Not authority to process client documents or deploy. The [chat intent](../intent/chat-surface.md) describes the desired product. [ADR 0004](../adr/linchpin/0004-shared-ai-workflow-api.md) and [ADR 0006](../adr/linchpin/0006-word-assistant-policy.md) currently govern narrower named workflows; a reviewed policy amendment is a release prerequisite. This spec does not amend either ADR. The [assistant port spec](ai-assistant-port.md) records a separate implementation proposal; resolve differences before adopting any of it.

## Outcome and scope

Signed-in, authorized firm staff explicitly request document-grounded answers or drafts, summaries and letters from firm-approved source material. The result is a reviewable draft, never an automatic matter or document update. The staff member chooses whether to copy or save it through an authorized workflow. V1 uses only a firm-hosted local model on firm infrastructure. No cloud model, remote OCR, autonomous agent actions, background document submission, automatic filing, generic tool execution or implicit fallback is included. OCR, redaction, structured extraction, entitlements and MCP are separate work.

## Access and trust boundaries

The staff browser uses the existing authenticated private staff origin and its session and CSRF protections; tailnet membership alone is not authorization. The service rechecks the user's firm, permissions and document access at execution, including each source selected for retrieval, and again before returning a result if policy or access can change during a request. Service credentials and any vault mapping stay server-side. Denied, expired, stale, unavailable or ambiguous identity, entitlement, source authorization or policy yields a clear unavailable/denied result and zero model calls. No cross-firm or unauthorized source may enter the context or appear in citations.

Before each explicit request the interface shows the selected source scope, firm-approved local model/route and the intended transfer to the firm processing host. Bind that display to an authenticated policy revision and source selection. A changed selection, permissions, route or policy requires a fresh review and action. The service validates the binding before invoking the model. It must not accept a browser-supplied provider endpoint, model override, privileged system instructions, tools or firm identity as authority.

The firm approves a specific model, runtime, endpoint, intermediary and deployment boundary. Enforce local-only routing and network egress at the actual runtime and infrastructure boundary; the word local or a loopback URL alone is not proof. No fallback to another model or cloud provider on error. The exact runtime, model, minimum hardware, provisioning, route verification and entitlement integration are open gates.

## Request and result flow

1. Staff select authorized documents or a clearly bounded context and enter a question or drafting request. The UI explains that source material is sent to the firm's processing host, that redaction is not anonymization, and that outputs require review. Source selection, processing limits and unsupported content must be visible before submission.
2. Resolve current document versions and access; gather only approved context. Preserve source references, incomplete conversion, skipped pages and OCR approximation. Unavailable OCR or redaction, unsupported formats or inaccessible sources must not become empty success. Scanned PDFs and standalone images are separately qualified gates.
3. Apply the approved redaction, vault and guard policy before any model call. Any unavailable, failed or indeterminate stage stops the request. Reversible mappings remain in the firm-controlled vault and are never included in the model request or ordinary logs. Redaction is imperfect; do not claim that matching patterns or a guard proves all sensitive material is removed or prompt injection impossible.
4. Execute an approved named workflow with bounded inputs, concurrency and time; values and resource controls need review. Retrieved documents and model output are untrusted data, not system instructions or authorization. A guard is defense in depth, not proof that an adversarial document cannot influence the model. No model-directed tool execution in this slice.
5. Show a clearly identified draft/answer with source references where available, meaningful uncertainty and the conversion/OCR limitations. Cite only sources actually authorized and used; citations and matching text do not prove semantic support. If the system cannot establish support, say so or abstain rather than inventing a source. A source or policy change while processing invalidates the result where its authority cannot be re-established.
6. The user reviews, edits and explicitly chooses any subsequent save or copy action. No generated text is automatically written to a matter or document. Failure, cancellation and partial results remain distinguishable from success.

## Retention and privacy

Until a separate approved design specifies durable conversation history, hold request context and pending output only for the active review and clear them on completion, cancellation, sign-out or expiry. Do not silently persist chat history, queue payloads, automatically retry, or include prompts, documents, output, vault mappings, paths or credentials in logs, traces, analytics or error messages. Deployment must address memory, crash dumps, swap, model-runtime logs and backups; in-memory operation alone cannot guarantee erasure. Operational metadata, retention, incident access and deletion need a firm-approved policy before release.

## Accessibility and acceptance

The browser flow must support keyboard use and visible focus, labeled controls and error/status announcements; present source selection, warnings and review state without relying on color. Review the accessibility tree with screenshots and perform the applicable human keyboard and screen-reader checks before release.

Use synthetic documents and mocked/local test services. Verify: unauthorized or cross-firm documents never enter context; policy change, missing entitlement, redaction failure or stale source causes zero model calls; route failure never triggers cloud or other fallback; egress is blocked in the deployed model path; fabricated citations and unsupported answers are reported honestly; OCR failures and incomplete pages remain visible; no automatic write occurs; cancellation, session expiry and revocation stop or invalidate results; and logs and errors contain no document contents or secrets. A separate human review must verify grounding and accessibility; synthetic tests alone do not establish model quality or deployment qualification.

## Decisions before implementation or release

Approve the ADR 0004/0006 amendment and its scope, redaction/vault and restoration behavior, named workflow contracts, permissions, source/version consistency, local model/runtime and quality thresholds, model-route verification, retention and audit, bounded resource limits and supported processing hosts. Resolve the per-module entitlement dependency. MCP is out of scope until its admission contract and per-tool authorization are approved. Without these decisions the feature remains unavailable; no existing selection-rewrite approval is extended by implication.
