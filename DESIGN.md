# Linchpin native UI design

Staff use only the browser application
([ADR 0028](docs/adr/linchpin/0028-browser-only-staff-app.md)). The native Sign,
Share and Admin apps are removed. The native guidance below is a historical
record; it applies now only to the Firm Setup window.
The staff PWA uses the browser presentation and accessibility decisions in
[ADR 0014](docs/adr/linchpin/0014-staff-browser-access.md). See the
[ADR index](docs/adr/linchpin/INDEX.md) for cross-product scope.

## Staff PWA workspace

The [Linchpin browser application workspace specification](linchpin/docs/staff-web-workspace.md)
governs browser workspace behavior. Use the
[Linchpin browser application prototype](linchpin/plans/prototypes/current/staff-web-workspace.html)
to compare typography, spacing and colour. It is historical for layout. The native Geist reference below retains its desktop scope.

### Panel placement

The staff PWA has four regions. Each region answers one question.

| Region | Question | Collapsible |
| --- | --- | --- |
| Rail | Where am I going? | Yes, to app icons with short names |
| Left panel | How is this task set up? | Yes |
| Workspace | Which item, or the open item | No |
| Right panel | What can I do with the open item? | Yes |

Left and right mean logical Start and End. This rule applies to every staff PWA
app and to Settings. Where the prototype places an item differently, this rule
takes precedence. It is a design target and does not claim that the current apps
conform.

#### Two states

| State | Rail | Left panel | Workspace | Right panel |
| --- | --- | --- | --- | --- |
| **List:** the user looks for an item | Open | None | Table with sort and filter | None |
| **Item:** the user works on an item | Closed | Task setup | The document or form | Tools for the open item |

The rail starts open for lists and closed for items. If the user changes it,
keep that choice for the session.

#### Where an item goes

Ask these questions in order. Stop at the first yes.

1. Does it take the user to different work, such as another app, an area, a
   saved view, drafts, sent items or records? Put it in the rail.
2. Does it choose what the workspace shows inside the open task, such as a page,
   file or section? Put it on the left.
3. Would it stay the same if the user opened another item in this task, such as
   recipients, a message or an expiry date? Put it on the left.
4. Does it describe or change the open item or the selection? Put it on the
   right.
5. Is it a personal or firm-wide default? Put it in Settings.

#### Rail

- The open rail shows names. The active app's areas and views sit below its
  name. Other apps stay closed.
- The closed rail shows each app with an icon and a short visible name. The open
  app's areas and views are below it as text, one click away. Do not give them
  icons. Settings places show only in the open rail, because the Settings page
  lists them. The phone bar shows apps only.
- Home is first, and app-wide Search is directly below it. Settings and Profile
  are at the bottom.
- The rail holds destinations, not actions.

#### Apps

| App | Rail, below the app name | Left: the task | Workspace: the item | Right: the open item |
| --- | --- | --- | --- | --- |
| Sign | New request, Drafts, Filed records | Tabs: Request (title, message, recipients, order) and Document (pages) | PDF | Field type, assigned recipient, selected field |
| Share | New share, Sent | Tabs: Share setup (message, recipients or link audience, link settings) and Files | File preview | None |
| Draft (proposed) | Documents | Documents in the task, and the details they share: court file, parties, lawyer | Editor | Details for this document, such as the deponent |
| Capture | Transcripts | None | Transcript with playback | Record is an app-wide tool, with its consent |
| Settings | Sections | None | Form | None |
| Bookkeeping (example of a larger app) | Areas, with saved views below each | None | Bill or invoice | Fields and files |

#### Supporting rules

- **Lists are for finding work.** Each row shows a readable name, state and date.
  Never use an internal ID as the name. Design and test lists with 200 items.
- **Review is a step, not a tab.** The workspace shows exactly what will go out.
  The panels stay visible and read-only. The final send or publish action is in
  the workspace header. A change to what will go out still invalidates the
  review. Each send needs its own review; there is no bulk send.
- **The workspace header has one main action.** Other actions look secondary.
- **The right strip has two groups.** App-wide tools, such as Record and later the
  Assistant, are above the separator and stay the same everywhere. Tools for the
  open task or document, such as Fields, are below it. Show a tool only when it
  works.
- **No content means no panel.** Do not fill a side for symmetry.
- **A collapsed side panel leaves an icon strip.** Each icon opens its tab. The
  [staff workspace prototype](linchpin/plans/prototypes/current/staff-web-workspace.html)
  shows both strips.
- **Unfinished work is never hidden, reopened or cleared by surprise.** When it is
  out of view, the rail marks its app and Home lists it under Continue. A command
  that starts new work asks first: continue the named item, or start new. A page
  that cannot open an item says so and does not show an empty form in its place.
- **Each item has one home.** Another panel can show its value, but not a second
  control for it.
- **The left panel has at most two tabs:** one for setup, and one for pages,
  files or documents.

[ADR 0026](docs/adr/linchpin/0026-draft-app-plugin.md) puts all of a document's
fields in Draft's right panel. It governs Draft until an amendment is approved.

## Historical implementation plan and evidence

### Earlier native workspace direction

The owner approved the [Geist workspace concept](linchpin/plans/prototypes/current/linchpin-workspace-geist.html), with icon-only destinations on both supporting panes. It was the visual authority for the native Sign/Admin apps, which are now removed. It combines Linchpin sidebar organization, Unified document composition and distilled framing.

Use three primary regions with local headers: Start context/navigation, centre work and End contextual tools. The centre header owns active-item identity, state and relevant quick/task actions; **there is no full-width application toolbar**. Start has identity, workspace/search access and a bottom-anchored settings/account area, exposed only where real capabilities exist. Both side panes may remain open, resize and collapse independently; remember layout by app/task type, constrained to the current window. Geist is the selected interface face; native font packaging remains a separate implementation requirement.

The [design brief](linchpin/docs/ui-foundation/workspace-design-brief.md) records implementation boundaries and remaining constrained-space choices. The [technical/token audit](linchpin/docs/ui-foundation/workspace-shell-audit.md) records the pre-refinement source baseline. Approval of this visual reference is distinct from native implementation, product capability and platform acceptance.

The [prototype archive](linchpin/plans/prototypes/archive/README.md), including both Sign studies, is historical evidence only. Where older sections below call a prototype current or approved, those descriptions belong to that historical checkpoint and do not override this section. Written product/safety rules and existing app document ownership remain in force. Existing Word native chrome is not replaced by this Sign/Admin composition.

### Earlier plan

The remaining sections retain the earlier implementation plan and its evidence. Their visual-source and composition directions are superseded by the earlier native workspace direction above; product safety and native acceptance obligations still apply.

This document records the owner-agreed correction plan for the shared Linchpin UI foundation. The current Sign and separate PDF frontend demonstrate Craft integration and bounded functional behavior. **Visual conformance to the selected layout and approved product journeys remains open.** Passing compilation, tests or accessibility-tree checks alone does not establish design acceptance.

The first implementation stages must port the approved visual language into Craft before rearranging Sign. Each completed stage receives a separate reviewable commit. Owner review follows the implementation and evidence package; this plan does not authorize merging, publishing or deployment.

This document supplements repository/Craft rules and the approved workspace standard. It does not replace product-specific requirements, native host conventions or safety boundaries.

## Design sources and historical lineage

- [Shared workspace standard](linchpin/plans/workspace/shared-workspace-standard.md): shared region roles, native adaptation, panels, focus, accessibility and truthful states.
- [Unified drafting workspace](linchpin/plans/prototypes/archive/draftxspace-unified-workspace.html): owner-confirmed layout reference on 2026-12-13; matching icon-only strips on the Start and End panels, central document, contextual headers and collapsible supporting panes.
- [Approved Sign workspace v2](linchpin/plans/prototypes/archive/linchpin-sign-workspace-v2.html): Sign request journey, region membership, review/action flow and existing navy/neutral design inputs. Its labelled navigation is superseded by the selected matching icon-strip treatment for this alignment.
- [Sign user journey](linchpin/plans/workspace/linchpin-sign-user-journey-design.md): product behavior and implementation boundaries.
- [Prototype index and provenance](linchpin/plans/prototypes/README.md): approved foundation and selected supporting references.
- [ADR 0009](docs/adr/linchpin/0009-shared-native-ui-foundation.md): Craft reuse, app ownership and evidence-based packaging.

### Historical reference precedence clarified on 2026-12-13

The owner identified the Unified drafting workspace after reviewing the served prototypes. Use its matching icon-only tab strips and pane arrangement for layout comparisons. Each side has its own meaningful destinations; retain accessible names, tooltips, selected state and actual keyboard focus. The source uses Package / Documents / Outline at Start and Assistant / Fields at End. Those names describe its drafting workflow, not additional Sign features.

Product journeys still decide each app's content, permissions and actions. Sign keeps Request setup at Start and supported field tools/properties at End, with its exact metadata-only centre until rendering is real. Docs keeps native editor chrome and its existing pane/command model. PDF retains its document ownership. This selection adds no AI, multi-document package or provider capability.

The existing theme was derived from Sign v2. Retain its architecture and working configuration, but compare it explicitly with the selected Unified reference before declaring visual acceptance. The references use different type, spacing and panel measurements; a palette/control gallery cannot establish workspace fidelity. The [reference alignment inventory](linchpin/docs/ui-foundation/prototype-port-inventory.md) separates inherited values from the new layout target. The owner subsequently authorized completing phase 2 against this reference. Its [native specimen evidence](linchpin/docs/ui-foundation/theme-port.md) and [Impeccable critique](linchpin/docs/ui-foundation/unified-phase2-review.md) qualify the theme/sample gate; actual Sign adoption in stages 3–4 remains separate.

These prototypes are first-party HTML/CSS design artifacts. Their CSS supplies reference values and relationships; production remains native Rust. Do not ship its HTML/JavaScript, simulate its later workflows as implemented functionality, or add a browser shell around an existing native application.

The owner subsequently accepted the [full Sign task study](linchpin/plans/prototypes/archive/linchpin-sign-full-task.html) as a starting foundation and authorized its native port. Sign now uses a collapsed application rail, shared Field tools/Request status context, and a single supporting task in constrained space. [Native implementation and evidence](linchpin/docs/ui-foundation/native-full-task-implementation.md) record the scope and qualifications. This does not select a common host for Docs/PDF, approve assistant operations or establish native visual acceptance.

## Port the Linchpin theme through Craft

Configure the pinned Craft theme and existing components to express the approved visual language. Installing Craft's default theme is not sufficient visual adoption.

The table records the **original Sign-derived light-mode inputs** for traceability; the current Unified-based phase 2 configuration and native adaptations are in [theme-port.md](linchpin/docs/ui-foundation/theme-port.md). They are historical inputs rather than the current Unified token values. Use the current phase 2 configuration and its documented native adaptations for comparison:

| Design role | Reference | Native implementation requirement |
| --- | --- | --- |
| Main surface and ink | `--bg: #fff`, `--fg: #0d1117` | Distinguish main content from supporting surfaces using theme tokens. |
| Primary accent | `--primary: #1a3a5c` | Use the navy accent for appropriate emphasis and primary actions. |
| Supporting surfaces | `--sidebar: #f8f9fa`, `--muted: #f1f3f5`; document surround `#e9edf1` | Preserve the surface hierarchy without implying a rendered page. |
| Borders and controls | `--border: #c5cbd2`, `--control: #8793a0` | Use quiet dividers and clearly bounded inputs. |
| Secondary text | `--subtle: #5d6673` | Keep supporting information readable at the required contrast. |
| Focus | `--ring: #0e5a96`; visible 3px CSS outline | Map to a clearly visible native focus treatment and actual keyboard focus. |
| Status | danger `#a51d2d`, success `#1f6b45`, warning `#765700` | Pair status colour with meaningful text and accessible announcements. |
| Shape | 6px general radius; 4px inputs | Prefer the prototype's restrained rounded rectangles over a universal pill treatment. |
| Typography | 14px/1.5 system font; differentiated title, section and label weights | Use native/system typography and Craft type roles with the same hierarchy. |

These are reference inputs at ordinary scale, not universal physical-pixel constants. Map them to Craft tokens, styles and fitting upstream component APIs. Do not scatter raw colours, fonts or dimensions through application panels. Record any native adaptation and why it preserves the design intent.

Preserve system light/dark appearance, contrast preferences, reduced motion and scaling through Craft's supported mechanisms. Define and verify corresponding theme behavior rather than forcing the prototype's light palette onto every mode. Text needs 4.5:1 contrast; controls and focus indicators need 3:1. Colour alone must not identify recipients, selection, errors or completion.

Use existing Craft button variants to distinguish primary, secondary, quiet and destructive actions. Reuse fitting controls, icons and notices. Do not implement a parallel widget toolkit or wrap every upstream button. New assets/dependencies remain subject to repository provenance and licence rules.

## Workspace composition

| Region | Required direction |
| --- | --- |
| Native chrome and application context | Preserve host-native window conventions. Provide clear Linchpin/application identity and global-action hierarchy without duplicating established chrome. |
| Request column | Group existing recipients, invitation message, destination and review controls here. Request / Pages / available Outline follow the approved journey as actual capabilities become available. |
| Centre | Establish document title, device-local draft state, autosave/error hierarchy and the primary document/task surface. Keep diagnostic hashes and storage paths in expandable details. |
| Tools column | Group field-addition tools and supported selected-field properties here. Keep request setup out of the field inspector. |
| Panels and rails | Use matching icon-only destination strips at Start and End, contextual headers, compact named collapse controls, quiet dividers and recoverable rails from the Unified layout. Map supported app destinations before coding; retain input and selection when changing visibility. |
| Status and recovery | Keep meaningful status and recovery actions discoverable and reachable independently of collapsed supporting content. |

The selected Unified reference uses 18rem / flexible / 20rem columns (288 / flexible / 320 CSS pixels at its default 16px root), a 56px pane header, 12px body padding, 44px tab targets and 48px collapsed rails. The earlier Sign reference uses 270/300px columns and a different density; those values are historical theme inputs, not proof of alignment with the selected layout. Use native tokens and host sizing, record intentional adaptations, and compare the resulting proportions at matched logical viewports and scale.

Collapse/expand must retain edits and selection, remove hidden bodies from focus navigation, restore real focus to a sensible visible control and announce changes away from focus. Keyboard and non-drag alternatives are required. Narrow layouts and 200% scale must retain access to the primary work and supporting tools.

Prototype controls for unavailable capabilities must not become functional-looking placeholders. A missing rendering, page, outline, filing or provider capability requires an explicit, truthful state. Existing native Docs chrome and document ownership remain intact; the Sign composition is not a blanket replacement for Docs.

## Ordered implementation and acceptance gates

| Stage | Work | Exit check |
| --- | --- | --- |
| 1. Design inventory | Extract the approved surfaces, accents, typography, spacing, radii, button hierarchy and focus styling. Map each to actual pinned Craft APIs/tokens. | Concrete mapping records configuration, gaps and intentional native adaptations. |
| 2. Implement Linchpin theme | Port the reference design values through Craft; configure surfaces, accents, button variants, typography and focus styling. Preserve system appearance, contrast, motion and scaling. | Native control samples demonstrate the intended light/dark appearance, contrast and keyboard focus. Required dependency changes are isolated from adoption. |
| 3. Apply theme to Sign | Replace the default appearance. Establish document-title, local-draft, autosave/error and action hierarchy. Put diagnostic details behind a disclosure. | Matched prototype/native captures show consistent visual hierarchy; preparation and recovery checks still pass. |
| 4. Correct composition | Apply the selected Unified pane arrangement and matching icon-only strips to supported Sign destinations. Put request setup at Start and field tools/properties at End; refine contextual headers, spacing, dividers, rails and narrow layouts. | Matched captures show the selected layout treatment; existing actions remain reachable. Both strips expose names, tooltips, selected state and real focus. Collapse/expand retains state; unsupported behavior stays truthful. |
| 5. Prove reuse in PDF | Apply the same theme to the separate PDF frontend while preserving its backend/document ownership. Compare actual common configuration. | Both consumers demonstrate the same visual language; record direct consumption or a justified minimal shared crate. |
| 6. Visual acceptance | Compare prototype/native captures at matched desktop and narrow sizes, plus native 200% scale. Pair native captures with accessibility trees and rerun relevant checks. | Every material difference is corrected or explicitly documented for owner review. Visual acceptance remains pending until reviewed. |

Maintain one writer for shared UI files and inspect shared-tree ownership/status before edits. Keep dependency upgrades, UI adoption, persistence/locking and imported-source changes separate. Preserve the existing investigation and unrelated work.

## Packaging and app ownership

Direct Craft consumption is the current implementation choice. Revisit it after the actual Linchpin theme and compositions have been exercised in Sign and PDF. Create `linchpin-ui` only if substantive common Linchpin presentation behavior used by both consumers warrants one implementation. A brand name or a few repeated upstream configuration calls alone does not settle the decision.

Any shared crate owns only proven presentation configuration/composition. Sign retains recipients, fields, review and local-draft policy. PDF retains its frontend/backend boundary and document/edit/save ownership. No application crate becomes another application's dependency; no document or recovery framework is introduced through styling.

## Safety boundaries

This section records the native Sign app. Current note (2026-12-26): browser Sign shows the PDF pages and sends only after an explicit Send. Placement accuracy is still not verified.

- Preserve local-only preparation and zero upload/provider calls before a future explicit Send. Send remains disabled in the present local-preparation build.
- Preserve model-owned autosave, failed-save close protection, retry, explicit Resume/Discard, recovery guidance and review invalidation.
- Keep draft ownership/locking work separate. UI adoption must preserve those states when integrated; visual evidence does not prove concurrent safety.
- Until rendering is implemented and verified, preserve exactly: `Preview metadata only — PDF rendering is not available in this build`.
- Do not draw a page canvas suggesting page-accurate placement. Evaluate `craft-ui-canvas` separately when rendering/placement requirements exist.
- Keep real rendering, provider workflows, recent-request service behavior and other later prototype functionality outside this theme/composition correction unless separately scoped.

## Evidence required for review

The review package must include stage commits, the token/API mapping, prototype/native comparison captures, verification results and a list of remaining differences. Visual acceptance is a distinct gate alongside functional and accessibility checks.

Compare the selected Unified layout against native hierarchy, matching icon strips, contextual headers, spacing, panel proportions, rails and information placement in equivalent supported states. Compare theme colours, type and control variants separately and record adaptations from the earlier Sign-derived configuration. Match logical viewport sizes and record native pixel scale; do not infer 200% rendering from a requested zoom value alone. Review light/dark behavior, narrow layouts, focus, errors and unsupported states.

Every native screenshot requires its matching accessibility tree. Verify names, roles, state, editability, actual focus, hidden-body exclusion and live announcements. Widget-tree evidence does not establish screen-reader/platform-adapter qualification.

Run focused build/test/clippy, formatting, `cargo xtask layers` and relevant WASM checks; run asset checks when assets change and affected-workspace checks for pin changes. Do not regenerate visual baselines to hide mismatches. Report unrun checks and platform limits explicitly. Completion claims must distinguish Craft integration, functional proof, prototype fidelity and owner acceptance.
