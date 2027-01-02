# Linchpin web workspace

This document governs workspace behavior, and the staff app itself shows the
current layout. The [browser workspace prototype](../plans/prototypes/current/staff-web-workspace.html)
is historical for layout: it was approved before the four-region layout of
2026-12-24. It still shows the approved typography, spacing and colour. [ADR 0014](../../docs/adr/linchpin/0014-staff-browser-access.md)
governs the staff origin, Auth session and Share encryption.
[Panel placement](../../DESIGN.md#panel-placement) decides which panel holds
each item.

## App rail and workspace

- The far-left rail holds every destination. It opens to show names and closes
  to app icons with short visible names. It starts open for lists and closed
  for an open item, and keeps the user's choice for the session.
- The rail order is Home, Search, the apps, then Settings directly above Profile
  at the bottom. Show Search only when it works. Sign out is in Profile. Plan &
  usage and firm administration are Settings sections, with access determined
  by the responsible service.
- The open rail shows the active app's areas and views below its name, such as
  Drafts and Filed records in Sign. The closed rail shows the apps, and
  the places of the open app. The phone bar shows apps only.
- The open rail shows the firm name. A workspace selector needs actual choices.
  A single firm is shown as text.
- A list view uses the full workspace without side panels. Comparable items use
  a table with a readable name, state and date, and with sort and filter.
- Sign orders its tabs **Request**, then **Document**. Request contains the
  Recipients disclosure, message and optional local destination note. Document
  contains page thumbnails.
- Share has one left panel without tabs (owner decision, 2026-12-26). From top to
  bottom it contains the files, the message and **Link settings**. A file row has
  a file-type icon or a thumbnail. **Add files** appends to the selection. Link
  settings show the current expiry, access and password choices, which apply to
  the whole share regardless of the selected preview. A link audience is
  presented as a link audience.
- Capture shows a transcript in the centre in place of the recordings.
  **Recordings** goes back to the list and returns focus to the same row.
- New request, New share and the tasks on Home start new work. If unfinished work
  is in the tab, ask first and name everything that a new start clears. An app's
  own rail link and Continue on Home return to the work.
- A second PDF in Sign removes the placed fields only after confirmation. If the
  new file does not open, the first PDF and its fields stay.
- The centre previews the selected Sign page or Share file. A multipage Share
  file has page navigation within its own preview. File navigation moves
  between files in the share. A file without a supported preview still shows
  its name, type and size. Share previews are produced locally before upload.

## Tools and review

- Tools shows context above its tabs. Sign shows the document name, page,
  draft state and selected field when present.
- Sign Tools includes field placement and assignment. Share has no Tools panel
  until it has content for one. An app without Tools content shows no Tools
  panel.
- Review is a step in the centre, not a Tools tab. The user starts it
  explicitly for the current draft. The centre shows exactly what will be sent
  or shared, and the panels stay visible and read-only. When available, the
  final send or publish action is in the centre header. Changing what will be
  sent or shared invalidates the prior review. Exception: when staff read a
  conversation and write a reply in a side panel, Send stays in the panel with
  the reply and the centre header has no main action. The reply needs the same
  review.
- **Ask Assistant** is the last Tools tab in each app that supports it. Do not
  show the tab before it works. Draft is the one exception (operator decision,
  2026-12-26): its tab says that Ask Assistant is not available yet. Once enabled, switching apps, tabs or panels
  preserves the conversation and draft within the signed-in session. Indicate what the
  Assistant follows and what is attached as separate states. Persistent
  conversation history requires its own product and data decision.

## Collapse, focus and width

- Expanded panels use matching headers, context areas and horizontal tab rows
  with visible names. The collapse buttons sit in the panel headers.
- A collapsed panel leaves an icon strip. Each icon has a name and opens its tab.
  Collapse moves focus to the strip. On the right, app-wide tools are above a
  separator and tools for the open task or document are below it. Hidden controls leave the focus order. Switching apps restores
  that app's panel and draft state in the active session.
- Wide layouts can dock both columns. Intermediate layouts show one docked
  panel when the centre would otherwise be cramped. On a phone, the rail
  becomes a bottom bar with at most five destinations, and **More** opens the
  full rail. One panel opens at a time. Selecting a
  page or file, or returning from review, restores the relevant centre view
  and focus. The prototype breakpoints illustrate these transitions.

## Prototype and runtime

The prototype is historical for layout. This table records what it did and did not
show.

| Surface | What the prototype demonstrates | Runtime boundary |
| --- | --- | --- |
| Sign | Sample document navigation, illustrative field placement and draft review | The prototype itself sends nothing. The separately configurable browser Sign implementation has its own behavior and qualification boundaries; see the [Sign PWA spec](../../docs/specs/sign-pwa.md) and [deployment runbook](../../deploy/app/README.md#browser-sign-optional-hosted-firm-service) for current limits. |
| Share | Local image previews, file selection, link settings and simulated review/publish | The existing browser Share module owns encryption and real product operations. The prototype sends no files and creates no usable link. |
| Profile and Settings | Sample identity, plan and usage, and shell controls | Real membership, plan activation and protected operations are governed by Auth and the product services. |
| Assistant | Persistent placement and unavailable state | There is no enabled chat, model call or conversation storage in the prototype. |

Use sample data only. See [asset provenance](../plans/prototypes/current/staff-web-workspace-provenance.md)
and the [prototype index](../plans/prototypes/README.md) for the source and
precedence of the visual references.
