# Linchpin web workspace

The operator approved the [Linchpin browser application workspace prototype](../plans/prototypes/current/staff-web-workspace.html)
as the visual reference for the PWA. Open it directly in a browser. This
document governs workspace behavior. The HTML shows the approved composition,
typography, spacing and interaction examples. [ADR 0014](../../docs/adr/linchpin/0014-staff-browser-access.md)
governs the staff origin, Auth session and Share encryption.
[Panel placement](../../DESIGN.md#panel-placement) decides which panel holds
each item. It takes precedence where the prototype places an item differently.

## App rail and workspace

- The far-left rail switches apps and stays available when the Workspace panel
  folds away. The reference shows Home, Sign and Share, with Settings directly
  above Profile at the bottom. Plan & usage and firm administration belong
  under Profile, with access determined by the responsible service.
- Workspace shows the active app and firm name. A workspace selector needs
  actual choices. A single firm is shown as text. When available, app-local
  Search sits above the horizontal icon tabs.
- Sign orders its tabs **Request**, then **Document**. Request contains the
  Recipients disclosure, message and optional local destination note. Document
  contains page thumbnails.
- Share orders its tabs **Share setup**, then **Files**. Share setup contains
  the Recipients disclosure, message and Link settings. It shows the current
  expiry, access and password choices, which apply to the whole share
  regardless of the selected preview. A link audience is presented as a
  link audience. Files contains file thumbnails or file-type icons, and
  **Add files** appends to the selection.
- The centre previews the selected Sign page or Share file. A multipage Share
  file has page navigation within its own preview. File navigation moves
  between files in the share. A file without a supported preview still shows
  its name, type and size. Share previews are produced locally before upload.

## Tools and review

- Tools shows context above its tabs. Sign shows the document name, page,
  draft state and selected field when present.
- Sign Tools includes field placement and assignment. Share has no Tools panel
  until it has content for one. An app without Tools content shows no Tools
  panel and no collapsed Tools rail.
- Review is a step in the centre, not a Tools tab. The user starts it
  explicitly for the current draft. The centre shows exactly what will be sent
  or shared, and the panels stay visible and read-only. When available, the
  final send or publish action is in the centre header. Changing what will be
  sent or shared invalidates the prior review.
- **Ask Assistant** is the last Tools tab in each app that supports it. Do not
  show the tab or its rail icon before it works. Once enabled, switching apps, tabs or panels preserves
  the conversation and draft within the signed-in session. Indicate what the
  Assistant follows and what is attached as separate states. Persistent
  conversation history requires its own product and data decision.

## Collapse, focus and width

- Expanded panels use matching headers, context areas and horizontal icon tab
  rows. The tab centres align across the two panels. The collapse buttons sit
  in the panel headers.
- A collapsed rail starts with its expand control. Workspace places Search
  below it. Tools places an info icon in the corresponding position. The
  info tooltip shows the current context on hover, focus or tap, with Escape
  dismissal. A divider precedes each set of tab icons. Both rails omit visible
  panel labels and align their first tab icons on wide screens.
- Expanding a panel restores its last eligible tab. An icon opens its own
  tab directly. Collapse restores focus to that tab's rail icon, or the
  expand control when no tab is available. Search opens Workspace to its
  searchable content and focuses the field. Hidden controls leave the focus
  order. Switching apps restores that app's panel and draft state in the
  active session.
- Wide layouts can dock both columns. Intermediate layouts show one docked
  panel when the centre would otherwise be cramped. Narrow layouts put rail
  shortcuts above the work area and open one panel at a time. Selecting a
  page or file, or returning from review, restores the relevant centre view
  and focus. The prototype breakpoints illustrate these transitions.

## Prototype and runtime

| Surface | What the prototype demonstrates | Runtime boundary |
| --- | --- | --- |
| Sign | Sample document navigation, illustrative field placement and draft review | The prototype itself sends nothing. The separately configurable browser Sign implementation has its own behavior and qualification boundaries; see the [Sign PWA spec](../../docs/specs/sign-pwa.md) and [deployment runbook](../../deploy/app/README.md#browser-sign-optional-hosted-firm-service) for current limits. |
| Share | Local image previews, file selection, link settings and simulated review/publish | The existing browser Share module owns encryption and real product operations. The prototype sends no files and creates no usable link. |
| Profile and Settings | Sample identity, plan and usage, and shell controls | Real membership, plan activation and protected operations are governed by Auth and the product services. |
| Assistant | Persistent placement and unavailable state | There is no enabled chat, model call or conversation storage in the prototype. |

Use sample data only. See [asset provenance](../plans/prototypes/current/staff-web-workspace-provenance.md)
and the [prototype index](../plans/prototypes/README.md) for the source and
precedence of the visual references.
