# LinchpinSign: approved request-workspace foundation

> **Historical (2026-12-24).** The native Sign app is removed. Sign is part of the
> browser application. See [ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md).

## Current visual precedence

The owner-approved [Geist workspace](../prototypes/current/linchpin-workspace-geist.html) is authoritative for the next shared workspace appearance and composition: three regions with local headers, centre-scoped document actions, bottom-left settings/account access and icon-only destinations on both supporting panes. The [older studies](../prototypes/archive/README.md), including both Sign prototypes, are historical visual evidence. Their toolbar, app-rail and font treatments do not override the current reference. Product-specific journey, authorization, privacy, review, persistence and recovery requirements below remain in force. The approved desktop concept does not settle native constrained-window behavior or qualify rendering.


**Status:** Owner-approved design foundation, locked on 2026-12-12 after reviewing the revised interactive prototype. This records a product/UI decision, not implementation acceptance, ADR ratification, provider qualification or release authorization.

[Open the archived Sign journey prototype](../prototypes/archive/linchpin-sign-workspace-v2.html). It is self-contained and can be opened locally. It represents a standalone native sender app using an HTML design mock; it is not a decision to ship JavaScript, a webview or a browser sender app. Production implementation remains subject to the repository's Rust/native architecture rules.

## Layout reference clarification (2026-12-13)

The owner confirmed the [Unified drafting workspace](../prototypes/archive/draftxspace-unified-workspace.html) as the intended pane layout, including matching icon-only destination strips on both sides. This refines presentation of the native implementation; the signing-specific journey and safety requirements below remain in force. Use supported Request/navigation destinations at Start and supported field tools/properties at End, each with accessible names, tooltips and real focus. Do not import drafting Assistant or Package functionality. The Sign HTML remains a signing-journey reference rather than the sole visual-layout authority; [DESIGN.md](../../../DESIGN.md) records the current precedence.

## Relationship to the shared workspace standard

This is the first approved example for the [Linchpin shared workspace design standard](shared-workspace-standard.md). That standard generalizes region roles, panels/rails, navigation, accessibility and truthful state. The [prototype index](../prototypes/README.md) preserves the selected layout and supporting reference snapshots with their provenance. This document retains signing-specific requirements; promoting the pattern does not add signing behavior, AI or multi-document packages to other products.

## Terms

- **Load locally:** Read a PDF on the sender’s device without transferring it to a server. Avoid: upload before Send.
- **Send:** The explicit confirmation that permits submission of the reviewed PDF, recipients and placements to the hosted service. Avoid: automatic send.
- **Filed:** Both the signed PDF and corresponding audit record have been verified in the firm repository. Avoid: signed means filed.
- **Request:** One signing workflow for one PDF and its recipients; not a multi-document DraftXSpace package.
- **Review:** Read-only confirmation of the document, recipients, fields, invitation message and firm destination before Send.
- **Local draft:** Unsent preparation on the sender's device, not uploaded or implicitly synced across devices.

## Why

The owner wants a standalone LinchpinSign workspace blending selected existing Linchpin and DraftXSpace prototypes, rather than a sequence of disconnected forms. The document remains central while the lawyer prepares a request, reviews it and explicitly sends. “Load locally” is deliberate: selecting or preparing a PDF must not upload it. Requests must be easy to scan in a table, without becoming another permanent side panel.

## Approved workspace and journeys

### Application and preparation

1. Open standalone LinchpinSign and choose **Add a document** to select a local PDF. Alternatively, choose **Prepare for signature** in Docs to hand over its exact reviewed PDF. Both enter the same preparation workspace. Neither path uploads.
2. Use the left column's **Request**, **Pages**, and available **Outline** tabs. Request contains recipients, invitation message, the configured authorized firm filing destination, and the review action. Pages navigates PDF pages; Outline is provided only when available, with a truthful absent state otherwise.
3. The centre displays the PDF, with access to every page. The right column contains field-addition tools and selected-field properties. Both columns collapse into narrow, usable rails, and expand again without losing the request state.
4. Enter recipients. The MVP supports parallel signing: all individual invitations are requested after explicit Send; sequential routing is outside the agreed MVP.
5. Place a Signature, Name, or Signing date field first, then assign its recipient in the right-side properties. New fields are visibly **Unassigned**. Use recipient names as well as colour; colour alone never identifies ownership. Dragging is not required: click-to-place and keyboard alternatives are required.
6. Unassigned fields block Send. Recipient details and the required signature assignments must be valid; a configured, authorized firm filing destination is required before Send and appears in review. Removing a recipient must not leave silently reassigned fields.
7. Preparation automatically saves locally, with clear **Resume** and **Discard** behavior. Local drafts appear separately from sent requests and are labelled **on this device**. Local draft custody, failure handling and actual durable storage must be implemented and verified; the prototype's memory-only simulation does not supply them.
8. Choose **Review before Send**. Review is read-only within the same workspace, presenting the exact PDF, recipient assignments, invitation message and firm destination. **Back to preparation** permits changes, which require fresh review. Freeze/rebind the reviewed snapshot across asynchronous operations; changing the PDF invalidates affected review and placements.
9. Only the explicit **Send for signature** confirmation permits upload of the reviewed PDF, recipients and placements to the hosted Sign API. LinchpinSign calls that API; provider credentials stay server-side. Prepare, select, preview, autosave, reopen and cancel must generate zero package uploads and zero invitations.

### Requests, recovery and permanent records

1. **View recent requests** is at the top right. It replaces the workspace with a full-width **Requests table**, rather than opening a side panel or dialog.
2. The table shows document, recipients, status and last activity; selecting a row opens that individual request. An unfinished preparation remains locally saved when switching. A separate local-draft view must not imply cross-device draft availability.
3. Requests and direct status/artifact access are sender-only. Shared firm-repository membership alone does not grant access to every sender's signing requests.
4. Service acceptance is not proof of invitation delivery. Recover a durably accepted submission without creating/distributing it twice. A genuinely uncertain outcome remains blocked across reopen/restart; missing or unknown safety state fails closed. No user-facing resend/clear shortcut bypasses operator reconciliation.
5. After Send, the submitted agreement is not silently editable. Permit cancellation of an unfinished request only with confirmed provider outcome; show pending/failure honestly and handle races with signing. Preserve prior signatures/history. Corrections start a new locally prepared request and need a fresh Send.
6. **Signed** means all required recipient steps are complete. **Filed** means both the signed PDF and corresponding audit record have been verified in the authorized firm repository.
7. Available completed artifacts may be downloaded by the authorized sender while filing is pending, with an explicit warning. Downloading is not filing. Partial delivery/retries must preserve artifact pairing, avoid duplicate permanent records and never falsely report Filed.
8. Docs keeps history, statuses and links, not a second signed-file archive. The repository is the permanent home; hosted copies are temporary, with exact retention timing still undecided.
9. In-app status changes cover completion, decline, cancellation, uncertainty and filing pending. Minimal sender emails on completion, decline and filing failure link to Requests without attachments. Delivery and deduplication require separate evidence. Manual signer reminders are outside this MVP.

### Recipient

1. Receive an individual invitation and follow its signing link to the shared browser signing site, scoped to that recipient's task—not the sender dashboard.
2. Review the document and complete assigned fields. Confirm the displayed name; this is not a claim of legal identity verification. The service fills signing date from completion with a documented timezone, subject to actual provider qualification.
3. See confirmation that **your step** is finished, not an unsupported claim that all recipients finished or the agreement was filed.
4. Optionally choose **Return to firm website**, using an approved configured destination; do not automatically redirect or rewrite provider invitation URLs.
5. An explicit **Decline**, with confirmation and optional reason, informs the sender. Merely closing the page is not a decline. Prior signatures/audit history are not erased; parallel-signing races need truthful provider-state handling.

## Locked decisions

The following questions met the interview's durable-decision threshold. The tables preserve the ratings given during the interview; ratings describe the product options, not measured implementation results.

### Where does the sender open LinchpinSign?

**Decision: A dedicated native desktop app for senders; browser links for recipients.**

| Option | User experience | Correctness | Risk | Recurring cost |
|---|---|---|---|---|
| **A: A dedicated native desktop app for senders; browser links for recipients** | mixed | good | good | good |
| B: A browser app for senders and recipients; PDF stays in the browser until Send | good | mixed | mixed | good |

Interview recommendation and trade-off: This fits the repository’s native-app direction and provides a clearer home for durable local preparation and Docs handoff. Its weakest axis is user experience: senders must install and update an app rather than simply open a website. Browser preparation can also keep files local, but draft durability and cross-app handoff need different design.

Rejected: A browser app for senders and recipients; PDF stays in the browser until Send. The owner accepted the recommended alternative and its stated trade-off; no additional owner rationale was recorded.

### What should happen when the sender stops preparing before Send?

**Decision: Automatically save a local draft and clearly offer Resume or Discard.**

| Option | User experience | Correctness | Risk | Recurring cost |
|---|---|---|---|---|
| **A: Automatically save a local draft and clearly offer Resume or Discard** | good | good | mixed | good |
| B: Save locally only when the sender chooses Save draft; warn before losing unsaved changes | mixed | good | good | good |
| C: No saved preparation in the MVP; closing discards it after a warning | poor | mixed | good | good |

Interview recommendation and trade-off: Explicit Save draft makes persistence intentional while preserving the agreed local Save/Reopen journey. Its weakest axis is user experience: forgetting to save can lose work after a crash. Autosave is easier to resume but retains sensitive drafts without a separate save decision; no-save removes useful recovery altogether.

The owner chose automatic local saving rather than the recommendation of explicit Save. Recovery convenience is accepted with the sensitive-local-draft retention risk; implement clear Resume/Discard and protected local storage, not silent cloud persistence. Explicit-save-only and no-save alternatives were not selected; no further owner rationale was recorded.

### Must a firm filing destination be configured before Send?

**Decision: Require a configured, authorized destination before Send; show it in final review.**

| Option | User experience | Correctness | Risk | Recurring cost |
|---|---|---|---|---|
| **A: Require a configured, authorized destination before Send; show it in final review** | mixed | good | good | good |
| B: Allow Send with no destination and ask the sender to resolve filing afterward | good | mixed | poor | good |

Interview recommendation and trade-off: The firm repository is the agreed permanent home, so a request should not start with no accountable filing destination. Its weakest axis is user experience: a configuration problem blocks sending. B avoids that interruption but risks stranded completed records; a manual download is not verified firm filing. A preflight cannot guarantee later delivery.

Rejected: Allow Send with no destination and ask the sender to resolve filing afterward. The owner accepted the recommended alternative and its stated trade-off; no additional owner rationale was recorded.

## Routine choices

- **Should multiple recipients sign in parallel or in a chosen order?** Parallel only for the MVP: invite all recipients after explicit Send
- **Where should automatically saved local drafts appear?** One Requests area with separate Drafts on this device and Sent views; no cloud sync for drafts
- **Which recipient fields must preparation support at launch?** Required signature; Signer name and signing date
- **Can a sender change or withdraw a request after Send?** Allow confirmed cancellation of an unfinished request; corrections start a new locally prepared request with a fresh Send
- **Who supplies the signer name and signing date?** Recipient confirms their displayed name; service fills the signing date from completion, with a documented timezone
- **May the sender download completed artifacts while repository filing is still pending?** Yes, offer available completed artifacts with a clear Filing pending warning; downloading does not mark Filed
- **What can a recipient do if they cannot or will not sign?** Offer explicit Decline with confirmation and optional reason; notify the sender and stop treating the request as completable normally
- **How should the sender hear about important changes?** Show clear in-app status changes for completed, declined, cancelled, uncertain-send and filing-pending requests; Also email the sender on completion, decline and filing failure, linking to Requests without attachments
- **How should the standalone request workspace blend the selected references?** Standalone app. #12 request/review structure, #13 balanced field tools, #15 design language and collapsible columns/rails, #1 shared Linchpin styling. Left: Request/Pages/available Outline. Centre: PDF. Right: field tools/properties. Recent requests top right replaces workspace with a full-width table. Place field first then assign recipient; unassigned fields block Send. Review is read-only, changes require returning to preparation. No AI or multi-document signing scope added. Owner explicitly approved revised interactive prototype.

## Verified facts and checks

- The four owner-selected references are own-work prototypes: Linchpin AI admin setup v3 (`<internal>/plan/ai-admin-design-archive/linchpin-ai-admin-setup-visual.html`); accounting AI panel (`app-accounting/docs/prototypes/ai-panel.html`); DraftXSpace review-and-export and balanced packages (`draftxspace/docs/prototypes/package-ux-redesign.html` and `package-ux-balanced.html`). They supply design language/layout/interaction precedent, not new AI or multi-document scope. Their source paths are historical references, not runtime dependencies.
- The archived HTML is an exact copy of the reviewed v2 artifact, with inline CSS/JS, system fonts, synthetic document content and no external assets. Its header records provenance. No third-party UI source or product assets were imported.
- The prototype runs on synthetic in-memory state only. It does not read real PDFs, persist across refresh, perform actual Docs handoff, authenticate callers, enforce a real tenant boundary, invoke a provider, send mail, file records or download valid artifacts.
- Browser checks ran with headless installed Chrome using Playwright: initial workspace; accessibility-tree headings and controls; validation of missing recipient signatures; field-first placement and recipient assignment; read-only review with no form inputs; return to preparation; collapse/expand rails; full-width Requests replacement; retained in-memory draft fields after switching; simulated accepted-send state without another Send action; mobile width with collapsed rails. Zero JavaScript page errors and zero external requests were observed on that tested path.
- Desktop (1440×1000) and mobile (390×844) screenshots and corresponding accessibility trees were captured; the desktop, review and mobile renders were inspected. This is not screen-reader-user or native AccessKit qualification.
- JavaScript syntax check passed. The design mechanical detector was rerun after a shadow-colour refinement and returned no findings. These checks do not prove PDF fidelity or product behavior.

## Risks

- HTML visual fidelity does not establish native implementation feasibility, accessibility, persistence, precise field geometry, provider compatibility or edition entitlement. Implement and qualify these separately.
- Automatic local persistence retains potentially sensitive drafts. Protection, failure disclosure and discard semantics need technical design; a memory-only mock does not satisfy the promise.
- Cancellation, decline, completion timestamps, return links and final artifact retrieval require capability checks against the pinned provider and its licence boundary. Unsupported capabilities must be reported, not presented as success.
- Availability of sender downloads before filing must not be mistaken for permanent custody or broaden artifact access. Neither accepted submission nor partial filing is a success substitute.
- No production approval, secret use, live uploads, invitations, licence purchase, provider modification or release follows from this baseline.

## Deferred

- Authentication mechanics remain separately scoped; caller authorization and sender isolation are required now, not deferred safety requirements.
- Exact hosted retention period, start clock, backup/deletion semantics and custody-failure handling remain undecided. Reopen before implementing retention or promising deletion guarantees.
- Hosted send-allowance scope remains unresolved: #79's five accepts per deployment per UTC month must not silently become a shared allowance across firms. Obtain an explicit decision before hosted accounting.
- Local storage design, supported PDF restrictions/limits and actual geometry are engineering/qualification work; reject unsupported input truthfully.
- Sequential routing, manual signer reminders, standalone non-PDF import, multi-document packages, AI assistance, a PDF-editor signing panel and Print handoff are not added by this design. Reopen only for an explicit scope decision.

## Open threads and issue alignment

- Epic #117 and #118–123 remain implementation/evidence work. This document locks the visual and interaction foundation; it does not close them or mark their acceptance boxes passed.
- #106 retains export-fidelity evidence; #107 retains separately authorized contained live-provider proof and still needs scenario alignment. #108 retains durable uncertain-send/fresh-client/operator-reconciliation proof. [ADR 0008](../../../docs/adr/linchpin/0008-api-only-signing-licence-boundary.md) records the accepted API-only Community boundary; #126 retains actual deployment/feature/notice verification before customer use, replacing the broad #115 gate. Their evidence is not supplied by a clickable prototype.
- The prior browser interview is paused; submissions queue until resume. The later chat decisions and explicit approval supersede its earlier generic wireframe. No unresolved chat objection remained when the owner said “this is a great foundation. lock this in”.

## Local draft ownership (implemented)

Local draft ownership is implemented in the native Sign app (#135–#137): when a second window on the same machine opens a PDF whose draft is already owned, it is blocked with a visible message and a focused Try again button, announced through the accessibility tree. There is no polling, no takeover and no stale-lock deletion; recovery happens only after the owning process exits normally or crashes, and only through the explicit Try again, which leads to the explicit Resume/Discard choice. The lock sidecar is never deleted by the app. This is local-machine only: ownership covers same-device windows and says nothing about hosted or cross-device custody.

## Baseline integrity

Approved HTML SHA-256: `f925e0ddf31c448bdc043c0a3057123d45cec002e1fdc039d054c12e746a0a6b`.
