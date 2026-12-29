# Linchpin shared workspace design standard

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

## Current visual precedence

The owner-approved [Geist workspace](../prototypes/current/linchpin-workspace-geist.html) is authoritative for the next shared workspace appearance and composition: three regions with local headers, centre-scoped document actions, bottom-left settings/account access and icon-only destinations on both supporting panes. The [older studies](../prototypes/archive/README.md), including both Sign prototypes, are historical visual evidence. Their toolbar, app-rail and font treatments do not override the current reference. Product-specific journey, authorization, privacy, review, persistence and recovery requirements below remain in force. The approved desktop concept does not settle native constrained-window behavior or qualify rendering.


**Status:** Owner-approved design standard. This document promotes the approved LinchpinSign foundation into the shared standard for Linchpin product workspaces. It does not claim a shipped shared component, completed accessibility qualification or migration of existing apps.

**First approved example:** [LinchpinSign design decisions](linchpin-sign-user-journey-design.md) and [interactive workspace prototype](../prototypes/archive/linchpin-sign-workspace-v2.html). The owner explicitly approved the foundation and then requested this promotion. The HTML is a design artifact, not a production framework choice. The [prototype index](../prototypes/README.md) also archives the selected Unified layout and three supporting references for request structure, field controls and collapsible rails, with provenance and checksums.

## Layout reference clarification (2026-12-13)

The owner subsequently confirmed the [Unified drafting workspace](../prototypes/archive/draftxspace-unified-workspace.html) as the intended layout reference, specifically its matching icon-only strips on both supporting panels. Use that treatment for the current native alignment, with meaningful per-app destinations, accessible names, tooltips, selected state and real keyboard focus. Sign's original labelled strip is historical journey evidence. Its recipients, field workflow, review, local-draft and Send boundaries remain in force; the selected drafting layout adds no AI or package scope.

[DESIGN.md](../../../DESIGN.md) records source precedence and current acceptance gates. This clarification does not claim that native adoption or visual acceptance has completed.

## Scope and authority

Apply this standard to task-oriented workspaces in the Linchpin product family, including document preparation, drafting and review. It is not a blanket redesign of every screen, nor a policy change for independent repositories outside that family. Settings, onboarding, authentication, simple forms and other surfaces use the structure their task needs.

Repository and Craft standards remain authoritative, including native Rust implementation, theme tokens, translations, registered commands, reusable library boundaries and accessibility. This document adds shared workspace interaction rules; it does not amend those standards. A native product keeps its established title bar, ribbon, rulers, menus, document windows and docking infrastructure where applicable. Do not wrap it in a copy of a browser mockup or add a redundant application shell.

The [Word panel and icon standard](../../docs/workspace/panel-and-icon-standard.md) remains the Word-specific adaptation. Its exact strip membership, document-window model and implementation gates remain product-specific. The selected matching icon-strip treatment is consistent with that Word adaptation; Sign's Requests table does not replace native document-window navigation. Any concrete conflict requires explicit review; this standard is not permission to silently change a specialized specification.

## Design principles

1. **The work is central.** Give the document or other primary task surface the centre and most available space. Panels support the work; they do not become a wall of equal-weight cards around it.
2. **Stable roles, task-specific content.** Use the same meaning for the logical Start side, centre and End side. Tabs, controls, actions and supported capabilities belong to each product.
3. **Progressive space, not lost functionality.** Collapsible columns and narrow rails give space back to the centre while keeping tools discoverable and keyboard reachable.
4. **Find work, then do work.** Use a suitable collection view to find an item, then a focused workspace to act on it. Comparable records normally use a table; a hierarchy can use a tree or list. A temporary navigation action must not acquire another permanent panel without need.
5. **Truthful state.** Show what is local, pending, accepted, complete, failed, unknown or durably stored according to that product's actual operations. Never show a later success state merely because an earlier operation succeeded.
6. **Shared vocabulary and mechanics.** Preserve control meanings, icon mappings, focus behavior and component anatomy across apps. Reuse the native implementation rather than maintaining parallel per-app widgets.

## Workspace anatomy

| Region | Shared responsibility | Product-specific choices |
| --- | --- | --- |
| Application chrome | Identity, context and global navigation appropriate to the host platform. Avoid duplicate titles and action bars. | Native title/ribbon/menu arrangement; whether the workspace is a standalone app or a surface within an app. |
| Logical Start (left in English) | Navigation and context for the active work: document tree, pages, outline or task setup. A tab group shows one active body at a time. | Tab names and order, supported bodies, presence of task setup controls. |
| Centre | The primary document, canvas or task surface, with an unambiguous active-item identity and meaningful state. | Editing/rendering engine, page tools, zoom, rulers and document actions. |
| Logical End (right in English) | Tools and properties scoped to the active item or selection. Explain when nothing is selected or a tool is unavailable. | Field tools, formatting, references or other supported inspectors. No placeholder tabs for future capabilities. |
| Collection view | A readable way to find and reopen work, with clear scope and state. It replaces the task workspace when that is the approved product navigation. | Table/tree/list, columns, filters, access rules and whether the native app already uses OS document windows instead. |
| Primary task action | An explicit, consistently placed action close to relevant task content, with a truthful pending/result state. | Review, Send, Export, Apply or Save according to product semantics. |

Start/End are logical directions, not fixed physical left/right assumptions. The interface can mirror. A task may omit either supporting column; it does not need empty space or controls to prove conformance.

## Panels, tabs and rails

- Expanded panels have a clear title or tab strip, standard collapse action, scrollable body when needed and contextual actions near their content. Keep primary actions reachable rather than burying them below a long scroll.
- Collapse a supporting column to a narrow rail when the host supports that interaction. The rail exposes a clear expand action and useful supported destinations, each with an accessible name and tooltip. The selected workspace alignment uses matching icon-only destination strips at Start and End; product standards decide their supported membership. Icon-only never means unnamed.
- Collapse/expand must retain the active tab, selection and unsaved work within the current workspace. Persistence across app restarts, floating/moving panes, width restoration and preference migration must be explicitly specified and tested by the implementation; a prototype does not settle them.
- Changing tabs shows only the selected body and does not switch the underlying document, reset its caret, submit a form or discard edits as a side effect.
- Selected state and keyboard focus must be distinct. Arrow keys navigate tab strips using the applicable native/WAI-ARIA pattern; Tab reaches the active panel. Hidden bodies cannot receive focus.
- Collapse or close while focus is inside a panel returns focus to a sensible visible control, normally its rail/expand control or relevant main surface. Reopening must not strand focus in hidden content.
- At narrow widths or increased interface scale, preserve a usable primary surface and reachable tools. Use the native dock's supported recovery pattern. Do not blindly copy HTML responsive overlays into a native app.

## Visual language and controls

Use active framework theme tokens for typography, surfaces, spacing, dividers, control sizes, ink, focus and status. Respect light/dark/system modes, interface scale, high contrast and reduced motion. Document zoom and interface scale are separate controls.

The Sign prototype's navy/neutral palette and restrained component density establish a reference relationship, not hard-coded cross-app colour values or fixed pixel dimensions. The shared language is consistent hierarchy, quiet framing, predictable controls and meaningful states. Native theme and platform behavior take precedence over prototype pixels.

Reuse the framework icon catalogue and established command-to-icon mappings. Keep one meaning per glyph across equivalent surfaces; do not create another icon set for each workspace. Decorative art does not become an extra focus target or duplicate spoken label. A new asset requires the repository's provenance and asset checks.

Controls expose translated visible and accessible names, roles, values and state. Text and accessible names follow the product translation path, with English keys. Use familiar buttons, tabs, lists, trees and tables for their actual behavior. Avoid invented clickable containers where native controls fit.

## Collection and workspace navigation

- A collection view identifies its scope: for example, this sender's requests or documents available in the current context. Do not imply authorization from a filter, row visibility or a shared storage location; enforce access at every actual read/action boundary.
- Use readable item identity, status and relevant metadata. Provide search/filtering when justified, with truthful no-results, loading and failure states. A generic collection view must not introduce a new document switcher where the product intentionally uses OS document windows.
- Opening an item scopes both panels and the centre to that item. Returning to a collection and reopening must not lose changes unexpectedly. Preserve unsaved work through the approved persistence mechanism or disclose the save/discard choice before navigation.
- Do not standardize Sign's automatic local saving across all products by implication. Each app must define what is saved, where, how failures are exposed and what survives restart. Distinguish local drafts from submitted or synced records.
- Deep links or other direct entry points apply the same authorization and state validation as collection navigation. A design mock of a link does not establish secure access.

## Editing, review and consequential actions

Direct manipulation needs non-drag pointer and keyboard alternatives. Selection must be visible, named and reflected in the inspector; changes to the selection must not leave the inspector editing a different object. Document objects and drawn surfaces need accessible semantics, not only pixels.

A read-only review mode is the shared pattern **when the product requires explicit confirmation of a consequential operation**. It is not compulsory for every edit or save. Review shows the actual values, destinations and material consequences being confirmed. Editing again invalidates the affected confirmation; dispatch must remain bound to the confirmed snapshot even across asynchronous replies.

Define validation, dispatch, acceptance and completion separately. A disabled action must explain how to resolve the blocking condition. Loading, unavailable, empty, failed and outcome-unknown are distinct states; unsupported behavior cannot be painted as success. Announce meaningful asynchronous changes without stealing focus. A notification that can disappear must remain discoverable in persistent state/history where the user needs it.

The product's data-transfer and confirmation contract decides when a server call is permitted. Sign's zero-upload-before-Send rule is mandatory for Sign, not a new offline-only rule imposed on every product. Conversely, adopting this standard does not weaken a product's existing privacy or confirmation boundary.

## LinchpinSign: first approved adaptation

The [approved Sign baseline](linchpin-sign-user-journey-design.md) specifies:

- A standalone sender app. Add a local PDF or accept the reviewed PDF from Docs into the same preparation workspace; no upload before explicit Send.
- Start tabs **Request / Pages / available Outline**; PDF centre; **field tools and selected-field properties** at End. Both side columns collapse to rails.
- Place a field first, then assign a recipient. Show **Unassigned** text and block Send until resolved. Recipient names accompany colour coding. Name/date/signature behavior remains provider-qualified.
- Read-only review in the same workspace, then **Send for signature**, or **Back to preparation** and a fresh review after changes.
- Top-right **View recent requests** replaces the workspace with a full-width table. Selecting a row opens the request. Local autosaved drafts remain distinct from sent requests and labelled as device-local.
- Sender-only requests/direct access, individual browser signer links, protected uncertain-send recovery and verified filing of both signed PDF and audit record. **Signed** and **Filed** differ.

These requirements, including recipient routing, notifications, cancellation, decline and filing gates, remain product requirements in the Sign baseline. They are not generic obligations for a document editor or a settings screen.

## Other adaptations and non-goals

- **Word drafting:** preserve native editor chrome and document windows; apply the [Word panel/icon adaptation](../../docs/workspace/panel-and-icon-standard.md) and its grouped docking follow-up (not in this repository). Documents/Outline is independently deliverable; Package, Fields and deferred Assistant do not become prerequisites. Do not replace Word's pinned reference or tab-strip decisions merely because Sign is the first approved shared-standard example.
- **PDF and other future workspaces:** map supported navigation and inspectors to the shared region roles in their own design review. This standard does not add a signing panel, request workflow, Print integration, editing feature or approval to a product that lacks it.
- **Settings and short tasks:** retain a simpler directory-and-content or single-surface design when sufficient. Do not manufacture a third pane.
- **AI:** borrowing an AI panel's collapsible mechanics does not authorize adding an assistant, network access or model calls.
- **Multi-document packages:** borrowing DraftXSpace's package layout does not add package semantics or multi-document signing to Sign.

## Implementation and adoption

The standard defines behavior and design vocabulary, not a second UI toolkit. Reuse existing native panes, theme tokens, commands and docking. Reusable widgets belong in the appropriate shared Craft library under repository rules; product pane membership and policy stay in the app. A generic library change and dependency revision move follow their own review gates. Do not copy the HTML mock into production or make another app's crate a dependency.

For each new or materially changed workspace, its issue/PR should name the standard and record:

1. Primary task and supported Start/Centre/End regions, omitted regions, tab order and host-native constraints.
2. Collection/open/return behavior and ownership of item state, document selection and persistence.
3. Keyboard, focus, accessible names/roles/states and non-drag behavior, including collapse, narrow layout and increased scale.
4. Validation, loading, errors, unknown outcomes and the exact meaning of each success state; review/confirmation rules when applicable.
5. Shared components reused or extended, product-specific policy and any intentional departure with its reason.
6. Checks actually run and limitations. Native screenshots must be paired with their accessibility trees; browser mocks are design evidence only.

Existing workspaces are not declared migrated by this document. Adopt during an explicitly scoped change rather than a silent cross-product redesign. Existing in-flight issues retain their dependencies and acceptance criteria. No mass rewrite, source move, release change or implementation PR is bundled into this standard.

## Review checklist

- [ ] The primary work remains central, and supporting regions exist for an actual task.
- [ ] Tabs, panels, rails and collection navigation use shared meanings without replacing valid native chrome.
- [ ] Supported actions are reachable by keyboard and without dragging; real focus follows changes and never stays hidden.
- [ ] Accessible names, roles, states and status announcements are present; colour is not the only signal.
- [ ] Narrow/increased-scale behavior preserves access to work and tools; state is not lost when changing views.
- [ ] Product save, transfer, authorization, review and success boundaries remain intact; no placeholder succeeds silently.
- [ ] Theme, translations, icons and reusable native components follow repository standards.
- [ ] Tests and screenshots/tree evidence are reported honestly. A design approval is not an implementation pass.

## Evidence boundary

The Sign HTML was inspected in desktop and narrow browser renders, with paired browser accessibility trees and tested core interactions. Its full check record and limitations are in the [Sign baseline](linchpin-sign-user-journey-design.md). It does not prove native docking, AccessKit/platform behavior, screen-reader usability, PDF fidelity, durable saving, provider capabilities, service isolation or firm repository delivery.

This promotion authorizes documentation of the shared design direction only. Production deployment, provider/licence decisions, live data use and release remain independently gated.
