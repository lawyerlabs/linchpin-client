# Linchpin Word: panel and icon standard

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

**Status: draft for review.** This standard describes the full native workspace design and separates it from the first implementation slice. It does not claim that the shared tab strips or every pane have shipped.

## Relationship to the shared workspace standard

This is the Word-specific adaptation of the [shared workspace design standard](../../plans/workspace/shared-workspace-standard.md). The owner-approved Sign foundation is that standard's first example, not a replacement for Word's native chrome, pinned DraftXSpace reference, icon-only strip decisions or staged implementation gates. Reuse the shared region, focus and state semantics; keep the product-specific rules below. Neither document claims that grouped native docking has shipped.

## Overview

Keep the document as the main working surface. The layout reference is the [locally archived Unified drafting workspace](../../plans/prototypes/archive/draftxspace-unified-workspace.html), confirmed again by the owner on 2026-12-13 for its matching icon-only strips. Original pinned source: [unified DraftXSpace prototype](https://github.com/lawyerlabs/draftxspace/blob/d2f2bb1d62b2d9965abdeb50d933160dcc1a2663/docs/prototypes/unified-drafting-workspace.html) (reviewed file SHA-256: `57232ac0cd83a481d41e9536629a95f5c89b6f3364ac897ea1585cba4a45db13`). Do not use the old `docs/three-pane-workspace-design-visual.html` for new design; [DraftXSpace PR #17](https://github.com/lawyerlabs/draftxspace/pull/17) adds the deprecation notice. Take the arrangement and workflow from the current prototype, not its assets, styling or editor implementation. The revised Linchpin mockup illustrates the native adaptation; where it differs from real WordCraft chrome, prefer WordCraft. See the workspace ADR and plan (internal).

## Colors

Use the active Craft theme for panel surfaces, dividers, text, icons, and hover, selected, disabled, and focus states. Follow WordCraft's interface appearance and scale settings (not in this repository) in light, dark, and system modes. Do not introduce a parallel pane palette, set the document's paper colour from a panel, or use colour alone to convey a state. Use framework tones for status rather than decorating Firm and My with separate colours.

## Typography

Use the framework's native text roles and the current interface scale. Panel titles and section headings use the shared hierarchy; rows, help and notices use normal interface text. A heading must also be a heading in the accessibility tree; bold text alone is not enough. Keep interface scale separate from document zoom. Translate visible and accessible labels through the app's English-key translation path.

## Layout

| Region | Native drafting workspace |
|---|---|
| **Start (left in English)** | A single icon-only strip, in order: **Package / Documents / Outline**. Workspace or package context belongs above it when available. **Documents → New from template** keeps Firm and My distinct even when filenames match. **Outline** reuses Navigation's Headings. Package navigates the package workflow; it is not a second switcher for OS document windows. No permanent Templates tab, and File → New retains its normal behavior. |
| **Center** | Show the active document's identity and save state using native WordCraft chrome. Keep the title bar, Quick Access, ribbon, rulers, editable DOCX canvas and status bar. Do not add a redundant header if the native title already carries the information, or recreate the prototype's browser toolbar. Opening a template starts a new unsaved document; the original stays unchanged. |
| **End (right in English)** | A document-tools pane scoped to the active DOCX, with a single icon-only **Assistant / Fields** strip, in that order. Show the active document's identity where it clarifies scope. Fields exposes supported values and distinguishes editable from read-only values. Assistant is part of the full design but deferred; do not ship an empty tab to match the mockup. |

Use logical start/end edges so the interface can mirror. Reuse the pane specs (not in this repository) and dock host (not in this repository) for native chrome, sizing, placement and remembered widths. Use theme spacing and size limits, not prototype dimensions. At narrow sizes keep the editor usable: a collapsed or hidden pane must remain discoverable and must not retain keyboard focus. The browser mockup's narrow layout is not the native docking specification.

### Delivery boundaries

| Step | Scope and exit condition |
|---|---|
| **1. Documents picker (#24 / PR #58 (internal))** | Use the registered standalone Documents pane with stock docking. Verify Firm and My paths, intact originals, an unsaved draft, and actual keyboard focus in its native window. Capture populated and empty/error states with their accessibility trees. Package, Fields, Assistant and grouped tabs do not gate this slice. |
| **2. Shared tab strips** | See the separate grouped native docking follow-up (not in this repository). Stock WordCraft's column docking does not provide these strips. Reuse or extend the native dock rather than adding a second shell. Verify one visible body per strip, keyboard selection and focus return, placement and resize behavior, and independent document windows. Reuse the existing Headings UI for Outline. |
| **3. Document tools and Package** | Expose each tab only when its supported workflow is available. Fields needs qualified DOCX storage and verified updates; Package has its own workflow and delivery gates. Assistant stays deferred and must not be implemented or connected on the strength of this visual design. |

## Components

### Panel anatomy and states

- Use a native pane header with a title, standard pane actions and a scrollable body where needed. Put the main action near its content and keep secondary actions quiet. Prefer simple lists and section headings over one decorative card per row.
- Keep loading, empty, unavailable and error states distinct. Firm loading or failure must not stop the user from choosing My. A notice is readable status text, not an editable input; avoid duplicate nodes in the tree. Announce meaningful asynchronous changes without stealing focus.
- Use native buttons for actions and use tab, list or tree semantics only when the control actually behaves that way. Expose each strip as a named tab list and associate each named tab with its panel. The selected tab and keyboard focus must be distinguishable visually and semantically. Support arrow-key traversal within the strip and Tab into the visible body; hidden content must not receive focus. Outline rows must expose expand/collapse state where applicable.
- Open panes through registered commands and make document changes through engine commands. From the keyboard, users must be able to enter the pane, reach its actions, and get back to the editor. Starting a draft puts real focus in the new document window; a painted highlight or focus remaining in the old window is not success. Closing or collapsing a focused pane returns focus to a sensible visible target.

### Icons and command labels

- Use the existing framework or WordCraft catalog (not in this repository) first. Map the same command to the same action glyph across panels, ribbon and Quick Access. If a command falls back to a missing or blank glyph, fix the command-to-icon mapping (not in this repository) rather than add duplicate art. Export PDF should reuse the export glyph, not Save or a new PDF drawing.
- The two workspace strips are icon-only by design. Give each tab its translated name and a matching tooltip; use a distinct glyph for Package, Documents, Outline, Assistant and Fields. Reuse familiar glyphs where their meanings match. Do not rely on colour alone for selection: include a visible marker such as an underline, plus a separate focus indicator. Use labels for template rows and document actions that benefit from an explicit name. Icon-only chrome such as Close and More also needs a translated name and a useful tooltip. Decorative glyphs do not get separate focus or a second spoken label. A tooltip never substitutes for an accessible name.
- If the catalog genuinely lacks a glyph, draw an original SVG in `crates/ui-egui/icons/` (not in this repository). Follow the app set's **20 × 20 design grid and 1.25-unit base stroke**; let the framework size and tint it. Use theme-controlled ink for new command glyphs rather than hard-coded accent or fill colours. Keep artwork size distinct from its hit target: aim for at least **24 × 24 interface points** or equivalent spacing around the control. Record provenance in [ATTRIBUTION.md](../../../ATTRIBUTION.md) and run `cargo xtask assets` for asset changes.

## Do's and Don'ts

- **Do** verify names, roles, states and actual focus in the same window as every screenshot. Check light and dark, normal and narrow at increased interface scale, and the native keyboard path. Use the in-app tree to catch semantic gaps; report platform accessibility or screen-reader verification separately.
- **Do** check text contrast (at least 4.5:1) and controls and focus indicators (at least 3:1), following the [Craft accessibility standard](https://github.com/storytold/craft-contrib/blob/main/standards/accessibility.md). Include Tab/Shift+Tab, activation, return focus, collapse/reopen and narrow recovery; give a keyboard alternative to drag-only actions.
- **Do** verify any changed glyph on the actual surface at its smallest supported size, with paired tree evidence and the action name intact. Test a panel in populated and empty/error states.
- **Don't** copy prototype pixels, create a custom icon set or palette for one pane, use icon colour as a state label, or claim a platform keyboard or screen-reader pass from an offscreen test.
