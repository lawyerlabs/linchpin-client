# Linchpin product and platform

<!-- impeccable:product-schema 1 -->

## Scope and authority

This is the owner-confirmed product baseline for the Linchpin family and the platform capabilities developed in this private monorepo. Linchpin is LawyerLabs' umbrella product family: tools a firm runs on its own deployment. Current product records cover Sign, Share and Admin; Docs and PDF are coming-soon family members. This extracted branch contains Sign, Share, Admin, Auth and their supporting services; component availability and qualification vary. This file records product purpose and boundaries, not implementation acceptance, release clearance or permission for live data transfers. Confirmed through Impeccable init on 2026-12-13.

The browser application also has three optional features that are built and not released: [Capture](docs/features/capture.md) (recording and transcription on the firm's server), [Draft](docs/features/draft.md) (Ontario court documents) and [External Plugins](docs/features/external-plugins.md). Draft here is not the Docs product in the table below.

Use [DESIGN.md](DESIGN.md) for the visual direction of the staff app. Use the linked product decisions and contracts for detailed behavior. Their individual statuses still apply: this baseline does not ratify proposed ADRs or resolve implementation gaps. Older upstream documentation and historical plans are evidence of their own scope, not proof of a shipped Linchpin capability.

## Platform

adaptive

Firm staff use Linchpin **only in a browser over the firm's Tailscale
network**, at one private HTTPS origin per firm. They still sign in; tailnet
membership does not authorize a request. There is no native staff app
([ADR 0028](docs/adr/linchpin/0028-browser-only-staff-app.md)). CLI and MCP are
not customer access paths. Existing code, development tools and provisioning
utilities do not establish additional supported paths.

External Share recipients and Sign signers use scoped browser links without
Tailscale. These expose only their recipient workflow, not the staff workspace
or staff APIs. This direction supersedes older desktop or alternate staff
access directions in the product records. See [ADR 0014](docs/adr/linchpin/0014-staff-browser-access.md)
and [ADR 0015](docs/adr/linchpin/0015-firm-container-stack.md) for the browser
session and deployment boundaries. This policy is not evidence of rollout.

## Users

- Lawyers and legal staff draft, edit, review and prepare documents for consequential actions such as export and signing.
- Firm administrators and service operators configure approved integrations, identities, permissions and data handling. Firm extension authors are a separate audience for the proposed package authoring tools.
- Signing recipients are participants in the intended signing journey; their browser experience is separate from the staff sender workspace and remains provider-qualified.
- Share recipients open controlled links through a separate public viewer; they are not firm staff and do not join the private staff network.

## Product Purpose

Provide a coherent legal-work family in which people can draft editable documents, work with PDFs, prepare signing requests, and share notes and files through controlled recipient links without losing document identity, review context or control over data leaving their device.

| Product | Job and approved direction | Implementation boundary |
| --- | --- | --- |
| Docs / Word | Draft from templates, edit DOCX, review changes and export a PDF for the next task. Any customer-facing Linchpin drafting workflow follows the staff browser access policy. | Existing WordCraft editor, CLI and web entry points are the implementation base. Legal document fidelity, template/field workflows and Linchpin-specific integration need their own evidence. DOCX remains the editable source of truth. |
| PDF | Review and edit PDFs using the independent PDFCraft foundation, preserving its document/session and save ownership. | PDFCraft is a separately buildable workspace outside this branch. Import smoke checks and a separate native-boundary experiment do not qualify all editing, accessibility or recovery behavior. |
| Share | Review and send an encrypted share. Recipients open it at a separate public site. | Browser Share encrypts in-page before upload. |
| Sign | Prepare a request for one PDF, review the exact document and request details, and ultimately send only through an explicit action. | Configurable browser Sign provides firm-side encrypted drafts and explicit hosted-service sending; mail is required for Send. The browser shows the pages. Signing in sequence needs a paid Sign plan. Signers and the owner get completed copies by email. Placement accuracy, live delivery and end-to-end provider delivery and filing have separate qualification gates. |

Success means supported workflows remain understandable, accessible and recoverable; edits and handoffs affect the intended document; exports and status claims match verified results; and consequential operations retain their required review and authorization boundaries.

## Positioning

Linchpin combines a legal-document workflow layer with existing Rust document engines and Craft libraries. The shared foundation provides consistent presentation and interaction while each app retains its domain state and safety policy. It is not a new editor engine, a forked UI toolkit or a universal document/session framework.

Use the [workspace README](README.md) for branch orientation and the current code, scoped product records and verification artifacts to establish actual capability. Do not turn upstream feature lists, performance measurements or platform claims into Linchpin marketing claims without qualification.

## Operating Context

- Documents are real files. Adopting a family design does not replace document identity or save ownership with Sign's workspace model.
- Templates are source files. The approved drafting direction creates a new unsaved DOCX from an approved firm or user template rather than editing that template implicitly. Field representation and round-trip qualification are separately governed.
- Cross-app operations use explicit, reviewed snapshots and typed capabilities. A later document edit must not silently change an already reviewed or submitted PDF.
- An explicit document handoff can start a signing draft in the staff workspace. Ordinary printing must not create a draft. The shared workflow's offline proof does not qualify browser integration or live provider delivery.
- Services and firm policy are separate from browser presentation. Neither a browser UI nor a package manifest acquires provider credentials or arbitrary service privileges.
- Synthetic documents and mocks support development evidence. Client material, private corpora and credentials stay outside Git and require their own authorization for use.

## Capabilities and Constraints

### Document ownership, automation and delivery

Docs owns editing, layout, undo and document persistence. PDF owns PDF document/edit/save state; its separate frontend experiment leaves those operations with its persistent PDFCraft backend. Sign owns recipients, fields, review and local-draft policy. UI reuse must not move these responsibilities into a common presentation crate or make one application's crates dependencies of another.

Use registered commands and the responsible engine/model for supported operations. Preserve read/write roots and validation at actual file access in engineering tools. Their existence does not make an operation available to customers outside the browser.

Preserve independently buildable workspaces, upstream notices, attribution and licence boundaries. Generic reusable improvements belong in the appropriate Craft library. A shared Linchpin crate is justified only by demonstrated common behavior. Existing WASM targets remain development surfaces subject to their checks.

### Sign: current safety and intended journey

- Preparing or saving a draft must not submit it to the hosted signing service or invite signers. Only an explicit Send may authorize the reviewed submission. Browser Sign sends through the firm's Linchpin browser application relay only when the firm has configured the hosted signing service and firm mail.
- Distinguish device-local drafts from sent requests and cross-device state. Preserve durable save handling, explicit Resume/Discard, failed-save close protection, retry and review invalidation. Concurrent ownership work remains a separate safety track; styling does not prove locking.
- The browser shows the PDF pages. Where a surface cannot render pages, say so; do not draw a canvas that suggests page-accurate placement.
- The approved workspace places request setup on the left, the document in the centre, and field tools/properties on the right. It requires non-drag alternatives, visible unassigned fields and recipient identity beyond colour. Page-accurate placement is not yet verified. Browser Send validates recipient email addresses and requires the sender to confirm the firm's configured destination; sequential signing with more than one signer needs a paid Sign plan and is refused without one.
- Intended review is read-only and binds the exact document, recipients, fields, message and authorized destination. Edits require fresh affected review. Provider acceptance, invitation delivery, signing and verified filing are distinct outcomes. Filed requires both the signed PDF and audit record.
- Provider credentials and workspace mapping belong server-side. Preserve sender/firm authorization, durable uncertain-outcome recovery and protection against blind retry. The accepted independent API-only integration decision is not deployment, feature-entitlement or licence-conformance clearance.

The [approved Sign journey](linchpin/plans/workspace/linchpin-sign-user-journey-design.md) and [ADR 0008](docs/adr/linchpin/0008-api-only-signing-licence-boundary.md) govern this boundary. Saving a draft to the firm stack does not authorize sending it to the hosted signing service.

### Shared services, AI, packages and firm extensions

| Area | Recorded direction and status | Boundary to preserve |
| --- | --- | --- |
| Signing service | [ADR 0003](docs/adr/linchpin/0003-shared-signing-service.md) accepts a shared provider-neutral service boundary; [ADR 0008](docs/adr/linchpin/0008-api-only-signing-licence-boundary.md) accepts the independent API-only client boundary. Hosted tenancy and deployment verification remain separately governed. | Keep provider secrets and workspace mapping in the service. Do not infer that an older per-firm milestone settles later hosted topology or the current upload boundary. |
| Named AI workflows | [ADR 0004](docs/adr/linchpin/0004-shared-ai-workflow-api.md) remains proposed. [ADR 0006](docs/adr/linchpin/0006-word-assistant-policy.md) provisionally approves single-document rewrite policy for synthetic, mocked verification; it is not live-use approval. | Product owns context selection, target identity, review and local application of a suggestion. Approved provider/route, minimized input and explicit invocation precede any permitted request; no silent fallback or content-bearing logs. |
| Local document packages | [ADR 0005](docs/adr/linchpin/0005-local-package-model.md) accepts local project identity and ordered package membership; implementation is separate. Package is not a prerequisite for the first single-document Assistant workflow. | DOCX owns editable content and field values. Project metadata owns registration/order, with stale-write and recovery safeguards. No implied shared editing, field propagation or multi-document Sign request. |
| Shared workflows and firm packages | [ADR 0007](docs/adr/linchpin/0007-firm-plugin-host.md) accepts cross-product design for an offline proof; the post-build firm-package contract remains proposed. The confirmed intent makes Sign the first shared workflow; its record is not in this repository. | Shared workflow reuse and package installation are separate. Host retains document/window identity, consent, focus and stale-result handling. Installation, approval of exact package bytes and service authorization are distinct; a manifest cannot grant access or load arbitrary editor code. |

The [workflow scaffold](linchpin/contracts/firm-apps/workflows/README.md) records narrower action policy and proof limits, including allowance and AI-access restrictions for its scope. This product baseline grants no AI access, quota entitlement, provider request or live rollout. Do not universalize a scoped proof's deployment assumption or allowance into family-wide pricing or hosting policy.

## Brand Commitments

The owner has selected a coherent Linchpin product family using Craft rather than a forked design system. Existing WordCraft/PDFCraft implementation names and upstream credits are not permission to use restricted upstream marks as Linchpin branding. Canonical Linchpin brand assets retain the owner's brand rights; their provenance and authorized uses are recorded in [ATTRIBUTION.md](ATTRIBUTION.md). Public names and release assets require their own review.

The [Geist workspace](linchpin/plans/prototypes/current/linchpin-workspace-geist.html) is a historical native design reference. The staff PWA follows the [workspace spec](linchpin/docs/staff-web-workspace.md). The [Linchpin browser application prototype](linchpin/plans/prototypes/current/staff-web-workspace.html) is historical; [DESIGN.md](DESIGN.md) holds the approved layout, type, spacing and colour. Earlier prototype approvals below are historical lineage; they do not override the current visual references. This does not alter product capability or safety boundaries.

Use clear, factual language about documents, local drafts, review, save failures and consequential actions. Distinguish unavailable, failed, pending and unknown from success. The owner confirmed the [Unified drafting workspace](linchpin/plans/prototypes/archive/draftxspace-unified-workspace.html) as the layout reference, including matching icon-only strips on both supporting panels. App journeys retain their own destinations and capabilities. The [prototype index](linchpin/plans/prototypes/README.md) establishes design-reference provenance; detailed visual decisions remain in DESIGN.md and the workspace standard.

## Evidence on Hand

- Existing editor, CLI/MCP, web and PDF source trees establish implementation surfaces, not blanket product qualification. Check the relevant workspace and scoped verification before making a capability claim.
- The PDF import notes, which recorded build and synthetic smoke evidence, are not in this repository.
- Sign preparation and UI tests exercise local behavior; native theme samples and investigation captures provide bounded presentation evidence. Passing tests does not establish owner visual acceptance or full platform accessibility.
- [UI foundation records](linchpin/docs/ui-foundation/) contain the prototype/API inventory and native theme evidence. [Native design history](linchpin/docs/ui-foundation/native-design-history.md) retains the open composition and visual-acceptance gates of the native apps.
- Approved prototypes are first-party offline artifacts with synthetic, simulated state. They do not prove rendering, persistence, authentication, provider calls, delivery, filing or live AI behavior. Do not ship their HTML/JavaScript.
- No family-wide release clearance, customer testimonial, production integration guarantee, document-fidelity guarantee or general performance claim is established by this record.

## Product Principles

1. Keep the intended document and reviewed snapshot authoritative across windows, edits and asynchronous handoffs.
2. Make data transfer and consequential action explicit; enforce identity, policy and capability boundaries independently of presentation.
3. Preserve work and provide honest recovery. Unknown outcomes and failed persistence must never appear as completed success.
4. Reuse native platform and Craft capabilities while retaining app-specific ownership, automation and independently buildable products.
5. Ground capability and release claims in evidence of the same scope; distinguish product direction, implementation and qualification.

## Accessibility & Inclusion

Support keyboard operation without traps and non-drag alternatives. Move real native focus, preserve state when panels collapse, remove hidden content from navigation and announce meaningful status changes without unnecessary focus theft. Expose roles, visible-label-aligned accessible names, values, states and editability through the supported accessibility path.

Respect system appearance, contrast, reduced motion and scaling. Require at least 4.5:1 text contrast and 3:1 control/focus contrast; never use colour alone for identity or state. Preserve translation paths with English keys. Pair native captures with accessibility-tree evidence; widget-tree checks alone are not screen-reader or OS-adapter qualification.

## Open Decisions and Qualification

Keep staff browser authentication, legal document fidelity, field round trips, actual renderer/placement behavior, durable concurrent safety, native shared-workflow integration, provider deployment conformance, hosted tenancy and retention, AI live-use policy, and firm-package contract/installation qualification visible in their responsible records. Resolve conflicting historical plans against newer scoped owner decisions rather than silently combining them. This file authorizes no implementation expansion, credential use, release, publication or deployment.
