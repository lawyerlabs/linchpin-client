# Consolidated responsive workspace direction

The owner agreed on 2026-12-14 to use one shared workspace rather than three competing shell designs. This is an Operate surface for legal staff preparing documents and firm administrators checking configuration. The next visual candidate is [the consolidated study](../../plans/prototypes/explorations/workspace-refined/index.html). The [earlier comparisons](../../plans/prototypes/explorations/workspace-directions/index.html) remain historical evidence. Product baseline and native capability/recovery boundaries are unchanged.

## Composition

Document identity anchors Sign throughout preparation and review. On wide windows, supporting context and field tools can coexist with the work. The current renderer-unavailable fallback makes request preparation useful in the centre, exposes document metadata at Start and retains field tools at End. Document view explicitly reports metadata-only preview. It never displays a pretend rendered page.

Mobile Sign starts with the current preparation task. Recipients and Fields are sections of Prepare; Document and Review are distinct destinations. There is no additional step counter, duplicated Request/Document tab group or independent alternative shell. Only one primary next action is prominent. Optional message/destination data is disclosed when needed.

Review is read-only. It shows the relevant recipients and field assignments once, directs unresolved assignments back to editing, and reflects the same document/request. An in-memory study snapshot is invalidated on edits. It is not evidence of provider acceptance, rendering or visual field placement. Sending remains unavailable.

Admin shares the typography, local headers, supporting surfaces and dock, while its hierarchy follows tasks and evidence. Service availability, authorization and backup readiness remain separate facts. A response from one service cannot establish recoverability. Unavailable capabilities remain explicitly unavailable.

## Framing and interaction

Use typography, spacing and task relationships before borders. Inputs retain a boundary; whole sections do not need cards. Avoid repeated document identity, duplicate recipient counts and repeated headings for the current stage. The floating bottom dock adapts the first-party app-linchpin arrangement: one inset rounded tray, restrained elevation, icons above labels and a soft selected-state highlight. Keyboard focus remains visible.

Desktop panes retain independent session choices. Entering Review must not overwrite an unrelated pane preference. Validation can reveal and focus the pane needed to resolve the error. Narrow-window navigation preserves unfinished inputs and field selections. Recovery remains visible on every Sign destination and may take focus when a close is blocked.

## Craft/native handoff

| Responsibility | Existing owner | Implementation boundary |
| --- | --- | --- |
| Shared placement, dock, local pane geometry, focus restoration | `linchpin-workspace` over egui/Craft | Extend the shared presentation layer; keep document/service state out of it. |
| Typeface, neutral surfaces, action/selection/focus ink, geometry | `linchpin-theme` and pinned Craft tokens | Fit the design to existing semantic roles and font packaging; no parallel CSS/widget toolkit in the app. |
| Recipients, fields, review snapshot/invalidation, autosave/close/reopen | Sign preparation model | Reuse supported commands/model methods and retain automation/recovery rules. The prototype's synthetic state is not production code. |
| Availability, retry and evidence uncertainty | Admin service-availability model | Preserve fail-closed behavior and supported capability scope. No authentication, backup verifier or service integration is implied. |
| Desktop layout preferences | Existing Craft SettingsStore integration | Mobile destinations do not overwrite desktop widths/open states. |

Study dimensions communicate visual intent. Native control geometry, enlarged text and dock styling need a fitting token/component mapping during implementation; do not transplant the HTML or silently change global theme roles.

## Acceptance boundary

The browser study is a concrete design candidate, not a native implementation acceptance or release. Local verification exercises narrow/wide geometry, labelled controls, review validation/read-only state, invalidation, retained inputs, failed-save close protection, Retry, Resume/Discard and Admin's separation of service responses from backup evidence. Each capture has its browser accessibility tree. Native screenshots, keyboard/adapter checks, enlarged text and save-failure recovery remain required on the implemented surface; Windows/macOS and end-user screen-reader qualification remain separate.

No new native implementation, provider operation, real account, client document, push, merge, release or deployment is part of this design pass.
