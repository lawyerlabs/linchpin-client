# ADR 0006: Protect and target a single-document Word Assistant

**Status:** Provisionally approved by the owner as the policy basis for synthetic, mocked verification. Final acceptance and live use are not approved.

**Tracks:** [#18](https://github.com/lawyerlabs/linchpin-dev/issues/18); precedes [#19](https://github.com/lawyerlabs/linchpin-dev/issues/19)

## Context and scope

The owner confirmed AI assistance in the standalone Word drafting pilot and that Package [#17](https://github.com/lawyerlabs/linchpin-dev/issues/17) is not a prerequisite. This ADR proposes policy for one explicit `rewrite-selection` request against one open DOCX, not a Package, matter, chat or autonomous agent. #19 remains dependent on #18 and proves the review workflow with synthetic documents and a mocked provider. It is not authority to send client data or make live calls.

The [task inventory](../../../linchpin/docs/workspace/draftxspace-task-inventory.md) preserves protected-source and safe-review tasks, not DraftXSpace implementation. [ADR 0004](0004-shared-ai-workflow-api.md) is itself **Proposed**: it describes the shared named-workflow API and leaves desktop access to #18. The owner provisionally approved the Word-specific policy below. This does not change ADR 0004's status, finalize #18, or authorize deployment.

Evidence is limited: [#40](https://github.com/lawyerlabs/linchpin-dev/issues/40) / [PR #43](https://github.com/lawyerlabs/linchpin-dev/pull/43) exercised a loopback fixture with a fake provider and synthetic text, including zero calls on rejected requests. [#41](https://github.com/lawyerlabs/linchpin-dev/issues/41) / [PR #44](https://github.com/lawyerlabs/linchpin-dev/pull/44) report a successful synthetic live rewrite through a pinned OmniRoute route and a no-fallback failure check; the test relied on the gateway to enforce the pin where upstream attribution was absent. Neither proves desktop authentication, source classification, safe editor application, provider retention, or approval for client data. Earlier blocked attempts in #41 are not evidence of a successful direct OpenAI call.

## Provisionally approved policy

### Access and routing

Use the workflow service as a **relay**, not direct desktop-to-model access. The initial deployment serves only the operator on their workstation, so do not add a separate Word Assistant login or require an identity provider. Keep the relay off the network and restrict access to the operator's local user context, for example with OS-permissioned local IPC. A container or loopback address alone does not establish that boundary. Refuse requests if locality, caller access, or the enabled `rewrite-selection` grant cannot be established. Keep provider credentials in the relay, never in Word or in a DOCX. A shared or remote deployment is out of scope and requires a separate access decision; named-user sign-in is an option for that deployment.

For the initial rollout, the operator administers firm enrollment and workflow entitlements. The operator separately enables the workflow and approves the actual provider, model, intermediary and data terms for that firm before any live use. The service exposes the provider label and opaque policy revision over authenticated configuration; the client shows that label and sends the revision with the run. Recheck identity, permission and current approved configuration at execution; missing, stale, revoked, ambiguous or unavailable policy fails closed with zero provider calls. Provider errors and timeouts produce a safe error, never an unapproved fallback. A routing gateway is an additional recipient and trust boundary; a requested upstream pin or zero-data-retention setting is not proof the upstream or its handling was enforced. Approval must cover the complete route and its verifiable handling, or the route is unavailable.

### Consent and data minimization

Before the user invokes a labeled rewrite action, show the selected text to be sent and the approved provider/route; make clear that the selected text may be unredacted and leave the device. Invocation is the per-request affirmative action, not blanket consent or a second confirmation dialog. If text, target, provider label or policy revision changes before submission, require a fresh review and action. No submission on selection movement, focus change, pane opening or window switch. Do not send the rest of the document, metadata, local file path or document handle; reject a selection covering the whole document rather than silently uploading it. Only a supported typed rewrite goal accompanies the selection, not arbitrary context, tools or system prompts.

Automated redaction and anonymization are deferred. Manual removal of names is not a guarantee: context, quotations and indirect identifiers can re-identify a person. Do not label the text anonymized or imply privileged material is safe merely because it was edited. Firm approval and the user's action do not themselves establish legal authority or approve a live deployment. Until explicit production/data-handling approval, use synthetic text and mocks only for #19; a separate approved synthetic live verification is not approval for real documents.

### Raw and Body boundary

For the initial workflow, allow rewrites only when the entire selection lies within a recognized, editable **Body** region from an approved Firm or My template. Body classification is separate from field tags: a tag identifying an editable field does not grant permission to send its contents. Block the rewrite if the region markers are missing, ambiguous, or not preserved on save/reopen. A Raw/rough-note source is protected: neither send it to the workflow nor rewrite it in place. Block selections crossing Raw and Body, protected or read-only content, and any selection whose classification or boundaries cannot be established reliably. Do not infer Body merely from an unrecognized DOCX, a file name, absence of a Raw label, or its being editable. If the editor has no trustworthy classification yet, the Assistant stays unavailable for that source. A dedicated Raw type, automatic classification of arbitrary DOCX imports, and a separate notes-to-draft workflow are out of scope. #19 must demonstrate the approved-template boundary with synthetic documents, not claim generic DOCX classification is solved. A later separately approved workflow could generate a separate draft without changing Raw; it is not this rewrite.

### Retention and logging

Keep selection, instruction and suggestion in memory only for the pending review; clear them on reject, completion, document close, sign-out or application exit. Do not persist them as history, background queues, crash reports, analytics, traces, or service request/response bodies; do not automatically retry or replay. Normal user-approved application is an ordinary document edit, saved only by the user's normal save operation. Deny payload-bearing infrastructure or provider error logging too, and return stable errors without text, secrets or provider internals. This cannot guarantee removal from OS swap, backups or third-party systems; deployment must assess those risks separately.

Recommend operational logs limited to a random request ID, firm/app, workflow, provider configuration ID, outcome and latency, without document/selection identifiers or content; access-restrict them and delete after **30 days**, including replicas, unless a shorter applicable policy requires earlier deletion. This is a proposed maximum, not an existing retention decision. The firm must separately approve and verify provider and intermediary retention, training, access, region and deletion terms; a local no-logging rule does not bind them. If terms cannot be verified or meet firm policy, disable the route.

### Stable targets and review

The editor owns targets and mutations; the service returns a typed suggestion, never a document handle or edit. At explicit submission capture locally an opaque document-instance ID, its monotonic content revision, the selection's stable range/anchors and exact original selected text, plus the originating window/session and policy revision. An unsaved document also needs an instance ID; a path, title, current focus or matching text alone is not identity. Keep the unsent instruction and pending suggestion owned by that document and window, not a global pane. Switching focus or windows neither submits nor retargets it.

On result and again on Apply, resolve the original still-open instance and verify its window/session, revision, anchors, original selected text, editability, Body classification and current authorization/policy. If any cannot be verified, discard or mark the suggestion stale and require a new selection and request; never apply to the currently focused document as a fallback. Conservatively invalidate on **any** document edit, including undo/redo and changes in another view, even if the selected text appears unchanged. Closing/reopening or replacing the document invalidates the instance and pending work; a saved path is not enough to restore it. A shared document model must propagate revision changes across its windows; if that cannot be proved, refuse Apply. If authorization or provider policy is revoked while a request is in flight, discard its result; before Apply, recheck rather than treating a past approval as permanent.

The user reviews the result and explicitly accepts or rejects it. Reject changes nothing; Apply is one undoable edit to the verified selection only. Never save automatically, apply on response, or represent a refusal or provider failure as a successful rewrite.

## Examples for #19's synthetic, mocked verification

- **Fail closed:** The relay receives a request with no approved provider configured, a stale displayed policy revision, a caller outside the operator's local access boundary, or a Raw/unknown/mixed selection. The action is unavailable or returns a safe error; the provider receives zero calls and the document is unchanged. A timeout or provider failure also leaves it unchanged and does not try another provider.
- **Changed document:** Submit a Body selection in A, then edit elsewhere in A or undo an edit while the result is pending. Even if the selected words still match, the changed revision makes the suggestion stale; Apply is refused and a new request is needed.
- **Cross-window:** Submit in A in window 1, then open B in window 2. Switching neither submits an unsent instruction nor applies A's result to B. A suggestion may be reviewed only in its originating window against still-valid A; an edit to A from another view invalidates it. Closing A and reopening the same path also invalidates the old suggestion.
- **Explicit review:** On an unchanged, verified Body selection, Reject makes no edit; Apply changes only that selection and one undo restores it. No document is saved automatically.

These are proposed acceptance cases, not claims that #40 or #41 tested Word.

## Alternatives and consequences

- **Direct provider from desktop:** fewer service hops, but distributes provider credentials and makes firm policy, revocation, routing and consistent audit harder. Reject for this slice; a separately reviewed architecture could revisit it.
- **Anonymous loopback listener or credential shared across installations:** easier bootstrap, but does not limit access to the operator's user context. Reject for this deployment. ADR 0004's per-caller server credential remains a separate server-to-server proposal, not a desktop secret.
- **Local/offline model:** could reduce external disclosure, but model availability, quality and policy still need validation. Not a transparent fallback or a prerequisite for #19.
- **Automatic anonymization or another confirmation dialog:** neither makes unreviewed disclosure safe; anonymization is unproven and a second prompt does not replace the labeled informed action. The firm can decline the feature until a separately approved protection exists.
- **Rebase suggestions onto changed text or use the active window:** fewer retries, but risks changing the wrong passage or document. Invalidate conservatively instead. Dedicated Raw drafting and cross-document workflows remain separate decisions.

## Remaining decisions and gates

- Verify that the chosen local transport restricts calls to the operator's user context and cannot be reached remotely. #19 can mock the access check; no live deployment or existing entitlement is assumed.
- Verify recognized Body-region markers with synthetic approved templates, including save/reopen and missing or ambiguous markers, and decide how the UI communicates stale or protected state without claiming success.
- Confirm the final policy in #18. #19 must demonstrate the mocked cases, accessible review and headless domain commands before it can close. Synthetic implementation and testing must not be presented as final policy acceptance.
- Approve any deployment and route separately, including each provider, model, intermediary and data terms. The 30-day metadata cap is provisional; stricter verified firm policy takes precedence. Neither #41's test route nor this ADR authorizes live product requests or client-data processing.
