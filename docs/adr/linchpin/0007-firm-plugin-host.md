# ADR 0007: Shared Linchpin workflows and firm-installed packages

**Status:** Cross-product design accepted for an offline proof under #78. The firm package contract remains proposed pending separate disposition in #80. The
plugin host of the External Plugins amendment is built and optional.

**External Plugins amendment (lawyerlabs/linchpin-ops#64):** Operator approved on 2026-12-22. See the amendment at the end of this record.

**Decision in #78.** Separate two questions: how Linchpin products invoke the same workflow, and how a firm installs and approves a package without rebuilding a host. The confirmed product intent (internal) makes Sign the first cross-product case. A firm-installed intake form can prove package extensibility; it cannot prove that Sign works across hosts. The first cross-product proof uses a bundled test workflow and does not require post-build installation. #81 proves post-build installation separately with Intake.

## Cross-product workflow boundary

The [shared workflow scaffold](../../../linchpin/contracts/firm-apps/workflows/README.md) maps Sign's three launch paths and the separate Docs AI rewrite adapter. Share launch, lifecycle, consent and stale-result handling; keep PDF and Body selection capabilities and service contracts separate.

- **Shared Sign workflow:** review the exact PDF, prepare recipients and fields, and explicitly send. The signing service owns durable package state and provider credentials. Docs and PDF should ideally present the same workflow in a docked panel, not maintain separate signing editors. How they share the UI is open.
- **Host role:** Docs and PDF supply a PDF snapshot and own docking, focus, accessibility and window lifecycle. Print explicitly opens the same workflow with its generated PDF in an interactive Linchpin surface; ordinary printing does not open Sign or create a draft. No entry point passes arbitrary file paths or provider credentials. Replacing the PDF invalidates review and placement until checked again.
- **Offline proof:** invoke one workflow from native docks in Docs and PDF and a simulated Print handoff, connected to a fake signing service. Verify that the same typed snapshot handoff works for all three, opening the workflow creates no draft, changing the snapshot invalidates review, and sending requires explicit confirmation. This does not qualify production integration, full Sign UI, live Documenso compatibility, or delivery.

## Firm package installation (separate design track)

The proposal below describes a declarative package and Docs as its first installation host. Installing a package, granting access to document data, and authorizing a service request are three different acts. Do not load plugin code into the editor through this package mechanism. The cross-product workflow contract does not depend on this package format or on any chosen mechanism for sharing the Sign UI. This is a design, not an implemented feature or a change to signing or AI rollout gates.

## What is extensible?

A firm developer writes a small JSON manifest using a published schema and implements or reuses a service that speaks a supported workflow contract. The manifest itself is the installable file: no compiler, archive, scripts, DLL, embedded browser, network installer or package server needed. Each package contributes one Firm apps menu entry that opens its own declarative task pane. Authors choose fields, lists and actions; they do not choose only between a fixed Sign pane and a fixed AI pane. Restarting Docs to pick up an install or update is acceptable for v1. Adding a *new kind* of editor interaction requires a host release; changing a service behind a compatible contract does not.

Illustrative author input (not an accepted format yet):

```json
{
  "schema": 1,
  "id": "firm.intake",
  "version": "1.0.0",
  "label": "Start intake",
  "service": "firm-intake",
  "pane": [
    {"type": "text", "id": "request", "label": "Intake request"},
    {"type": "button", "label": "Submit request", "action": "submit"}
  ],
  "actions": [
    {"id": "submit", "operation": "intake.create", "inputs": ["request"], "result": "status/v1"}
  ]
}
```

`service` is a logical name, not a URL. `operation` identifies a business operation at that service, not a Docs command. On an explicit click, Docs checks approval for the package, service, operation and inputs; shows the destination and data in host-owned wording; and dispatches only the named values. In this example the service receives the typed request, **no document data**. The result is bounded status data, not executable UI. Opening the pane and editing a field do not submit anything. No scripts, arbitrary paths, command IDs or network templates.

## Extension surface and mini SDK

- **Discovery and launch:** on startup, read the machine-managed package directory; show acceptance or a specific rejection in Settings → Firm apps. Enabled packages contribute one entry to Firm apps. Selecting it opens a native task pane scoped to that window and document. Closing it drops unsent form state. A package does not patch the ribbon or replace the editor canvas.
- **Pane controls:** start with labeled text, choice, repeatable rows, buttons and status. Docs renders focus, keyboard navigation, validation, disabled states and accessible names. Allow only references to declared controls; reject malformed bindings rather than guessing. A new layout made from supported controls needs no host release.
- **Privileged controls:** reviewed-PDF preview with field placement, and eligible-selection suggestion review, are host components. They can be composed with ordinary form fields. A package cannot implement them in markup, change their confirmation text, or read their internal handles. The selected capability and service contract determine the wire data, not text interpolation. Applying a suggestion remains a local, checked Docs operation.
- **Service integration:** ordinary form actions use the proposed [versioned request, result and error contract](../../../linchpin/contracts/firm-apps/form-v1.md). The admin binds the approved operation to a service. Existing Sign/AI APIs need explicit adapters where their wire formats or policy handshakes differ. Do not invent a generic POST that pretends both already implement this contract.
- **Mini SDK deliverables:** a versioned schema and control/capability reference; a starter manifest and matching service handler; a local validator that uses the host's validation rules and reports the offending field; and an offline preview/test runner using the host renderer, a fake document and a recording service. The runner displays the exact mock request, or why no request was made, without production credentials. Provide Sign/AI composition examples as well as the intake example. Authors can use any backend language; no Rust editor checkout required.
- **Author path:** copy starter → describe pane and bind action → implement the service operation → validate → preview with synthetic data → hand the manifest, digest and requested grants to IT. IT deploys the service and approves the package separately. SDK validation is not an installation grant.

## Ownership and trust boundaries

| Owner | Owns | Must not own |
|---|---|---|
| Firm IT | Deploy package file; separately approve exact file digest, ID, allowed operations and named service connection through OS-admin-protected policy. Disable or remove it. | Provider keys in a package; grant based on ID or folder presence alone. |
| Docs host | Validate and list packages; render native accessible panels; hold document/window identity, selection and PDF snapshots; enforce policy and consent before dispatch; validate replies before display or edit. | Provider setup, arbitrary plugins holding a `Session`, access to client files by path, or silent transfer on opening a panel. |
| Firm package author | Describe an action using a documented interaction and compatible service; test against synthetic fixtures. | Grant permissions, override restrictions, or silently replace a destination. |
| Service operator | Provision the approved service and caller identity separately; authorize the caller on every request; protect provider keys; manage provider state and data handling. | Trust a firm, team, model or destination asserted by a manifest. Host restrictions do not control data after a service receives it. |
| Sign (#79) / AI (#18–19) | Define the product-specific forms, API semantics, errors and evidence. | Treat a host install as proof of provider compatibility, user identity or permission for live use. |

**Lifecycle.** For a managed Windows pilot, use the firm's normal software deployment or an admin copy to stage a bounded manifest under a machine-managed package directory. No email distribution or store account required. Publish the schema, one example per interaction, validation diagnostics and a local mock-service contract so IT need not edit Docs source. Only parse bounded regular files; reject duplicate IDs/keys, unknown schema/operations, unsupported interaction versions, invalid policy and hash mismatches. Hash and parse the same bytes. Compare the full package digest with policy from a separate protected location. A checksum shipped beside the package is not approval. No active policy means no access, including offline.

**Update and removal.** Stage a replacement and validate before switching. Reapprove its exact bytes and any changed operations or destination; never transfer broader grants implicitly. Retain the old known-good version for explicit rollback only if it is still approved. On disable, block new calls and discard pending results and editor handles, including in already-open windows. Check current policy at dispatch and again before consuming a result. Disabling cannot unsend a request already received by a service; service credential revocation and provider draft retention are separate operations. Uninstall removes local contributions, not user documents or remote drafts. Report invalid/unavailable packages without preventing normal editing. Use bounded requests and replies; no content-bearing logs and no automatic side-effect retries.

## Where it fits in the existing code

`crates/engine/src/cmd.rs` builds the static registry; `CommandSpec::run` in `crates/engine/src/lib.rs` takes a mutable session. Keep that interface internal. Register a small, fixed set of host operations addressing validated package IDs; runtime packages are records, not dynamic command implementations. Keep manifest validation and permission decisions independent of egui. Use the native pane layer (`crates/ui-egui/src/panes/`) for presentation. Keep network waits off the editor thread. CLI/MCP should report unavailable capabilities honestly and use the same checks for supported operations. An automation caller cannot manufacture a reviewed snapshot, bypass consent, use arbitrary paths or extend its automation roots. Do not enable upload via automation until an equivalent authorized review flow exists.

- **Reviewed PDF + form:** The host preserves the exact reviewed bytes and version, captures input and placements against that snapshot (page, rectangle in a documented page coordinate system, signer ID), and invalidates review when the PDF changes. Distinguish permission to save a draft from permission to send. The signing service maps fields to provider coordinates and owns reconciliation. `POST /v1/drafts` accepts raw PDF bytes, not recipient or field metadata. PR #92 (internal) added separate package reopen, save and explicit send operations in the hosted signing adapter (outside this extraction). Those additions are mock-tested, not qualified against the live provider; provider acceptance is not delivery confirmation. Use a fake signing service for #78 and assert the existing service operation boundaries. #79 owns the shared Sign workflow, including recipients, field mapping, persistence and delivery/status behavior, and tracks deployment verification separately. The #6–8 Fields sequence is unchanged.
- **Reviewed text suggestion:** The host verifies eligible Body, document instance, window, revision, range and text. Show the approved provider before submission; reject a stale target or service policy before applying a result. Only selected eligible text and the typed goal leave Docs as workflow input. `ee/services/ai-workflows/` owns its descriptor/revision, app grants and model policy. Missing trusted Body classification means unavailable; synthetic allow/deny fixtures are not proof that arbitrary DOCX can be classified. ADR 0006 remains provisional; #78 does not restart Assistant implementation.

## Firm installation delivery plan and acceptance gates

Use an ordinary firm-built app to prove installation into an existing build. If its author needs to change Docs to add a form or business operation using supported controls, the installation surface or SDK is incomplete. This is not a prerequisite for designing or proving the cross-product workflow boundary. Each stage below describes evidence to collect, not checks already passed.

| Stage | Deliverable | Acceptance gate |
|---|---|---|
| 1. Define the contract | Versioned manifest, pane controls, input bindings, service request/result types and operation grants. Specify compatibility rules and Windows policy location and permissions. | A reviewer can identify the destination and every value sent by the intake example. An undeclared input or unsupported version is rejected. |
| 2. Load a firm package | Implement package discovery, separate admin approval, a Firm apps menu contribution and Settings diagnostics. | Install the intake fixture **after** building Docs. Record the binary digest. Withhold approval, alter the file or approve a different destination: the action is unavailable and Settings explains why. |
| 3. Run intake end to end | Render its task pane and submit one named text field to a local recording service. No document permission. | Opening the pane and typing make zero requests. An explicit submit sends only the named field. Editing remains responsive on failure or delay; a late reply cannot restore a closed pane. |
| 4. Deliver the mini SDK | Release candidate starter, schema/reference, shared validator, offline preview, request inspector and IT install guide. | A developer without the Docs source creates a different form and service operation using the kit alone. IT installs it alongside intake in the **same binary**. No host edit or rebuild. |
| 5. Prove controlled document access | Compose the ordinary controls with host-owned PDF placement and suggestion review controls, using synthetic documents and mocks only. Specify PDF coordinate units and page origin before testing. | Verify signer, rectangle, page two and reviewed PDF digest at the mock. Cancel or replace the snapshot: no submission. Save draft: no invitation. Unknown outcome: no retry. Deny an AI selection: no outbound request. A changed document or different window cannot receive a stale edit. |
| 6. Qualify lifecycle and hand off | Exercise update, rollback, disable, uninstall, service failure, keyboard operation and accessibility. Record build, package versions, checks and limitations. | Disable one package during a pending call: no more dispatches or late edits; the other app still works. Roll back only to an approved digest. Remove both: normal editing still works. Pair keyboard checks and screenshots with accessibility trees. |

**Implementation tracking:** #80 delivered the form contract, validator and synthetic intake fixture; it does not prove package installation or cross-host reuse. #81 covers Windows package loading and diagnostics for Docs. Before making package identity, grants or format Docs-specific, distinguish shared package rules from Docs-specific discovery and presentation. Defer provider adapters and document access. Choose OS-protected caller credentials and transport before any non-mock integration; the offline proof does not settle that deployment decision.

**Alternatives:** compiling each app as a Cargo feature requires redistributing Docs; loading native code gives it access that Docs cannot reliably limit; a sandboxed code runtime would support richer offline apps but introduces a new execution and update boundary neither first case needs. Revisit only for a concrete workflow the supported controls and capabilities cannot express.

**Done for the design issue:** review the boundary, lifecycle and proposed offline proof. Running the proof requires separately scoped implementation. Passing it would not establish production identity, Documenso delivery, live AI route safety, platform-wide accessibility or permission to use client documents. No publication, credentials, provider calls or deployment are part of this decision.

## Amendment for lawyerlabs/linchpin-ops#80: Linchpin `app` plugins

**Status:** Accepted by the operator on 2026-12-22.

[ADR 0026](0026-draft-app-plugin.md) decision 2 adds the plugin type `app` for plugins that Linchpin makes and signs. A firm cannot upload one. The rules below stay unchanged for all other plugins.

## Amendment for lawyerlabs/linchpin-ops#64: browser Plugins host

**Status:** Operator approved on 2026-12-22. Implementation is downstream. This section does not accept the earlier native Docs package host, form-v1 or schema 1 package contract. Those remain proposals and are not replaced by implementation work from this draft.

### Host and backend boundary

- **Browser host only.** The host is a Plugins area in the Linchpin browser application (`services/app`), following ADR 0014's staff session, origin, CSRF and server-side delegated-token rules. There is no native Docs panel, native task pane or native plugin host under this feature. Host-presented pages do not hold product credentials, provider keys or plugin secrets in browser storage.
- **Firm-admin-approved private executable backends.** Each plugin has an approved manifest and a private executable backend service deployed for the firm, not an in-browser script, WASM module, manifest-supplied URL, command, header or credential. A firm administrator approves the package ID and exact manifest digest, action IDs, operations, bound input IDs and effects, the HTTPS destination or image digest, and the approved egress hosts, link hosts and declared key IDs. Staff access grants are separate from this approval. The host resolves destinations from protected firm configuration; installing or opening a plugin never grants a destination or credential by itself.
- **Contract versions.** This feature uses manifest schema 2 and wire 2. Schema 2 carries the plugin's declared identity, controlled form actions and read/write classification; wire 2 carries only the versioned request and bounded typed result/error for an approved operation. Unsupported schema or wire versions, undeclared fields, duplicate keys and unknown operations fail closed; there is no fallback to schema 1 or wire 1. The exact field set, error vocabulary and fixtures remain a separately reviewed draft.
- **Explicit confirmation for writes.** Opening a plugin and editing fields send nothing. A read may follow the host's ordinary dispatch rules. A write sends only after the user explicitly confirms a host-owned summary naming the plugin, backend service, operation and exact values to be sent. A changed value, destination, action, policy or manifest digest invalidates the confirmation. The host never retries a write automatically and treats a lost or ambiguous response as outcome unknown.
- **CanLII first.** CanLII is the first plugin. Its manifest, operations and backend follow this same approval, confirmation, entitlement and authorization path; it has no privileged host shortcut.

### Service-side authorization and enforcement

The firm plugin service owns policy enforcement, not the browser host or manifest.

- The service enforces the `external_plugins` module entitlement, the plugin's current firm approval, the caller's current access and role, and the declared operation on every admitted call. It rechecks the current module entitlement, approval and access before returning a result; disabling or removing a plugin blocks new calls even in already-open browser pages. An unavailable or unverifiable approval, entitlement or Auth answer fails closed.
- Auth gains distinct audiences `linchpin:plugins:management` and `linchpin:plugins:staff`, with exact audience matching and firm/installation binding. Management admits active firm administrators for approval, enable/disable, key and backend policy operations. Staff admits eligible active firm members for permitted plugin use. A management token is rejected on staff routes and a staff token on management routes. The service checks the delegated token through Auth admission with its own audience-bound service credential and also enforces plugin-specific target and operation access itself; Auth or host admission alone is not authorization. The exact operation names, policy version and role matrix are defined in the downstream authorization contract and require review before implementation merges.
- Provider credentials stay server-side in the plugin backend or the approved secret store named by deployment configuration, never in a manifest, browser page, host log or API response. The host does not log or cache secret material, approvals or delegated tokens.

### Installation keys and protected state

- The firm plugin service keeps protected service state for each plugin, keyed by plugin and declared ID. There is **one installation key per plugin/declared ID pair**, entered by a firm administrator and held by that service. The service stores the value in a private per-installation state volume available only to its service account. It updates the value atomically and supplies only the individual read-only key file to the approved backend. Approval and key state are not supplied by the manifest.
- Firm administrators may add, replace or delete an installation key through the management audience. The service never reads a key back to the browser or host application; the host application logs and caches none of it. A change takes effect on the next admitted call, without relying on a browser reload or cached host policy.
- Encrypted firm backups include the plugin service's protected state and installation keys, and restore preserves them only under the existing verified same-installation rules. A clone or unverifiable restore does not silently mint or reset keys.
- A plugin backend receives only its own plugin-specific key or credential material, mounted read-only where a file is used. It never receives another plugin's keys, Auth secrets, the firm credential, backup keys or the plugin service's protected state.

### Lifecycle and evidence

Installing or enabling a plugin requires current approval and the module entitlement. Replacing a manifest or backend requires new approval of the exact digest and changed operations or destination; existing grants are not widened implicitly. Disabling or removing a plugin stops new dispatches and discards pending UI state, while the service enforces the change independently of the host. A service that has already received a write may have acted on it; disabling cannot undo that remote effect. Implementation gates must show no native panel, service-side refusal on module, approval, role and audience mismatch, explicit confirmation for writes, no secret readback or logging, and next-call observation of key and approval changes.
