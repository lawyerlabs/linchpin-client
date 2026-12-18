# Workspace refinement design brief

Status: owner-approved desktop visual direction, refined after review of the combined Geist concept and icon-only pane destinations. This does not declare native implementation or platform acceptance. Impeccable 4.1.3 Shape and Operate guidance applied. No application implementation is included.

## Job, audience and outcome

Mode: **Operate**. Legal staff prepare and review documents; administrators configure supported firm tasks. Users need to identify their current work, find the next useful action and consult supporting information without losing edits or their place. Sign and Admin are the first comparison consumers. Other apps retain their native chrome and domain ownership until separately scoped adoption.

Success means a predictable arrangement, understandable navigation scope, independently usable supporting panes, recoverable layout preferences, and truthful task state. A visually quiet interface may still be dense when the work requires it.

## Selected direction

Use the [approved Geist workspace](../../plans/prototypes/current/linchpin-workspace-geist.html) as the authoritative visual reference, combining Linchpin sidebar organization with Unified document composition. Earlier studies are [archived](../../plans/prototypes/archive/README.md) as historical evidence. Preserve fitting Craft components rather than introduce a parallel toolkit. Use restrained neutral surfaces, consistent native typography, quiet dividers and accent for meaningful actions/selection. Avoid nested cards and extra headings used only to fill space.

```text
+----------------+--------------------------+----------------+
| Linchpin       | Item, state and actions  | Document tools |
| Workspace/find |                          | Context        |
| Icon strip     | Primary work             | Icon strip     |
| Task context   | Document or active task  | Tools          |
|                |                          | Properties     |
| Settings       |                          |                |
| Account        |                          |                |
+----------------+--------------------------+----------------+
```

The three primary regions are a vocabulary, not mandatory occupancy. Headers are local to their region; there is no full-width application toolbar. A short settings task may omit a supporting pane. Start/End are logical directions and mirror appropriately.

## Confirmed owner decisions

- Provide designed arrangements rather than arbitrary docking. Both side panes may remain open simultaneously. Opening one does not, by itself, authorize closing the other.
- Side panes collapse independently and can be resized. Keep primary work usable; determine the actual constrained-space fallback from content and measured available space, rather than an unconditional one-pane rule.
- Put relevant quick/task actions in the centre header, alongside active-item identity and state. Exact command membership remains a per-task design decision. Keep identity/workspace/search at Start and settings/account access anchored at its bottom, outside scrolling task content. Use icon-only destination strips on both sides with accessible names, tooltips, real focus and distinct selection. A command palette is a possible later enhancement, not a prerequisite for this scope.
- Defer a cross-application rail until real supported application switching serves an integrated workflow. Do not reserve empty space or expose future destinations as active controls. Removing Sign's existing unavailable-app rail is proposed follow-up implementation, not a completed change.
- Remember pane widths and collapsed states by application and task type across sessions. Adapt restored geometry to the current window; layout preferences must not save, discard or submit product data.
- Use code-first implementation with native screenshots and accessibility-tree review. This workflow preference is stored separately from product truth.

## Interaction and continuity

| Transition | Required behavior |
| --- | --- |
| Collapse / expand | Preserve input, selection and pane destination; hidden bodies leave keyboard traversal; move real focus to a visible appropriate control and announce the change. |
| Change pane destination | Change supporting content without implicitly changing the active document or submitting a form. |
| Resize pane | Adjust its width while retaining the other pane and work state where space permits; offer a keyboard alternative to dragging. |
| Resize window / enlarge text | Recalculate usable space; never silently discard work. Exact fallback priority remains to be demonstrated in matched Sign/Admin examples. |
| Restart / switch task type | Restore valid presentation preferences scoped to app/task type, constrained to current available room. Product recovery remains app-owned. |
| Save or preference failure | Product save failures retain existing recovery protections. Define a non-blocking, truthful preference-write failure policy before implementation. |

A Reset layout action is recommended for recoverability; its scope and placement remain proposed. A narrow supporting view that replaces the centre must have a named route back. Such replacement is a fallback to validate, not a universal rule approved by the interview.

## Content, states and evidence

Use synthetic fixtures. Compare empty, typical and overflowing recipient/field/task lists; long filenames and translated labels; selected/unselected controls; no selection; pending draft Resume/Discard; failed save and Retry; unavailable, denied, failed and recovered Admin checks. Large-list bounds and performance budgets need measurement rather than invented targets.

Assess wide, constrained and short windows, light/dark appearance, increased text scale, keyboard focus, and supported high-contrast/reduced-motion preferences. Match logical viewport and record actual native scale. Pair every native screenshot with its accessibility tree. Existing captures are historical evidence, not a fresh test of future refinement.

Keep Sign's local-only preparation, explicit future Send boundary, exact metadata-only preview notice, review invalidation and failed-save protection. Admin availability does not establish backup readiness. Layout reuse does not confer service authorization or document ownership.

## Implementation boundaries and path

1. Review the [technical and token audit](workspace-shell-audit.md). Settle only the open fallback/reset/preference decisions needed for implementation; do not repeat the confirmed interview.
2. Map shared geometry and header roles to fitting pinned Craft APIs and existing tokens. Keep generic widget work in Craft; shell-specific placement and product policy have distinct owners. Isolate any dependency change.
3. Produce annotated Sign/Admin arrangements with actual supported content, then implement shared resizing and presentation-preference behavior in a scoped change. Preserve native host conventions and automation reach.
4. Apply hierarchy, centre-header and navigation refinements. Validate state retention and failure recovery, followed by one bounded visual/a11y review and at most one confirmation round.

No arbitrary docking, application integration, new signing/rendering capability, AI feature, provider call, product persistence rewrite, upstream import or CI change is included. No public publication, release or deployment follows from this brief.

## Review gates

- Shared pane mechanics agree across Sign and Admin; simultaneous left/right operation is demonstrated where space allows.
- Geometry follows named shared roles and current text scale; legitimate layout arithmetic remains local.
- Preferences survive restart by app/task type and recover safely from invalid/stale geometry without altering documents.
- Controls expose translated names, role/state and actual focus; selection differs from focus; keyboard resize/collapse works.
- Meaningful status and recovery remain reachable independently of pane visibility.
- Record actual checks, native platform limits and intentional adaptations. The desktop visual reference is owner-approved; fresh native evidence still requires owner review before native acceptance.

Sources: root PRODUCT.md and DESIGN.md; approved workspace standard and Unified reference; shared shell and Sign/Admin source at `be64975e459fb96023596b5bfd2334053d7b5950`; owner decisions in this session.
