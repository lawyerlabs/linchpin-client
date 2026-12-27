# Linchpin workspace design references

## Current staff browser workspace

The staff app and its [written spec](../../docs/staff-web-workspace.md) are the
current reference. The [staff web workspace prototype](current/staff-web-workspace.html)
is historical for layout since the four-region layout of 2026-12-24. It still
shows the approved typography, spacing and colour, and the [provenance record](current/staff-web-workspace-provenance.md)
covers the embedded assets. Earlier PWA iterations are
[superseded](archive/README.md#superseded-staff-pwa-studies).

## Current native visual direction

**[Approved Geist workspace](current/linchpin-workspace-geist.html)** — the owner-selected combination of Linchpin sidebar organization, Unified document composition and distilled Geist styling, including icon-only destinations on both supporting panes.

Use this reference for shared native workspace appearance and composition. [Viewing instructions and scope](current/README.md), [design brief](../../docs/ui-foundation/workspace-design-brief.md), and [DESIGN.md](../../../DESIGN.md) record the decisions and native implementation gates. The interface has three primary regions with local headers; document actions are scoped to the centre. Settings/account access is anchored bottom left. There is no full-width application toolbar.

## Archive

The [archive](archive/README.md) contains all six earlier prototypes, including **Sign workspace v2** and **the full Sign task study**. Their HTML bytes and original checksums are preserved. They are historical references, not competing visual authorities. Do not restore their fonts, labelled strips, outer application rail or full-width toolbar merely because an older record calls them approved.

Written [Sign journey/safety requirements](../workspace/linchpin-sign-user-journey-design.md), app-specific authorization, document ownership, persistence/recovery rules and native host conventions remain authoritative for behavior. The current visual approval does not add product capabilities or migrate every app. The pinned Unified snapshot remains available for historical Word-specific adaptation evidence.

## Artifact boundaries

These HTML files are synthetic design studies, not shipped software. The current concept does not prove PDF rendering, field placement, authentication, durable saving, sending, app switching or service integration. The native reference fetches its fonts into an ignored cache. The separate PWA snapshot embeds its pinned font and licence for offline review. Do not enter real documents, client information or credentials.
