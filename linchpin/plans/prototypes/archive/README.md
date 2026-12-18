# Historical workspace studies — archived

**These files are not current visual authority.** Use the [approved Geist workspace](../current/linchpin-workspace-geist.html) and [current index](../README.md) for new appearance and composition work. The owner explicitly directed archiving the Sign studies and making the new work authoritative.

All six HTML snapshots below are preserved byte-for-byte. Sign v2 and the full-task study retain historical journey/verification value; their layout, fonts, app rail and toolbar treatments must not override the current direction. Written product requirements, privacy, saving, review and recovery rules remain in force independently of these visuals. The Unified snapshot remains the historical source for native Word-specific adaptations; this archive does not migrate Word or replace its native chrome.

## Superseded staff PWA studies

The approved [staff web workspace](../current/staff-web-workspace.html) and
[written spec](../../../docs/staff-web-workspace.md) supersede earlier local
PWA iterations. This includes the Unified PWA v1–v5 series, the Finance-shell
PWA adaptations, and subsequent Sign, Share, dynamic-panel, layout and icon
rail studies. Those linked local HTML files stay at their original paths with
a superseded notice to preserve existing review links.

The standalone Finance study and native Geist workspace retain their own
scope. The Accounting AI panel below remains a historical design input.

## Why these were archived

| Study | Reason |
| --- | --- |
| Sign workspace v2 | Earlier font, labelled navigation and composition; retain signing journey evidence. |
| Full Sign task | Earlier app rail, outer shell and constrained-layout policy; retain native-port history. |
| Unified drafting workspace | Predecessor to the combined Geist/Linchpin refinement; retain pinned original and icon-strip lineage. |
| DraftXSpace balanced package | Earlier container/control treatment and drafting-specific content. |
| DraftXSpace review and export | Earlier full-width toolbar and action/composition study. |
| Accounting AI panel | Supporting rail/panel inspiration with different application structure; no AI authority. |

## Preserved original index

The following is a historical record. Approval/current-status language below describes its original checkpoint, not today's visual precedence.

# Workspace prototypes

These self-contained HTML files are **offline design artifacts**, not production applications. Open them locally in a browser. They use synthetic data and simulated actions; they do not establish actual persistence, authorization, PDF export, signing, model connectivity or repository delivery. Do not enter real documents, credentials or client information.

## Approved foundation

- [LinchpinSign request workspace v2](linchpin-sign-workspace-v2.html): the first approved Sign journey example of the [shared workspace standard](../../workspace/shared-workspace-standard.md). Its [product baseline](../../workspace/linchpin-sign-user-journey-design.md) records the decisions and qualification gaps.

## Current layout reference (owner-confirmed 2026-12-13)

- [Unified drafting workspace](draftxspace-unified-workspace.html): selected for the pane arrangement, central document and matching icon-only destination strips on both Start and End panels. Each strip has its own named destinations, selected state, tooltips and keyboard navigation.
- Exact first-party source: `lawyerlabs/draftxspace` at `d2f2bb1d62b2d9965abdeb50d933160dcc1a2663`, `docs/prototypes/unified-drafting-workspace.html`. The selected local source and this unchanged copy both have SHA-256 `57232ac0cd83a481d41e9536629a95f5c89b6f3364ac897ea1585cba4a45db13`, matching the previously pinned [Word panel/icon reference](../../../docs/workspace/panel-and-icon-standard.md).
- The owner confirmed this file after comparing the served references. It supplies layout authority for the current alignment; Sign v2 continues to supply signing-specific journey and safety requirements. Detailed precedence and native acceptance gates are in [DESIGN.md](../../../../DESIGN.md).
- Its Package / Documents / Outline and Assistant / Fields destinations describe drafting. Product-specific membership remains governed by each app. Its AI/privacy wording, package behavior, sample document and browser editor are not adopted product policy or implemented capability. Production remains native Rust; reuse Craft icons and controls rather than copying this artifact's implementation or assets.

## Full Sign task study (proposed composition)

- [Full Sign task within an outer workspace](linchpin-sign-full-task.html): the owner-selected direction for design exploration. Global navigation starts collapsed; Field tools and Request status share one contextual pane. Narrow/enlarged layouts replace the primary view with one supporting body at a time.
- This is a new first-party study, not a replacement of the approved Sign journey or Unified layout authority. Its actions and error/retry states are simulated; no AI workflow, real rendering, persistence, application switching or provider behavior is implemented. Production remains native Rust.
- [Region policy and native-port implications](../../../docs/ui-foundation/full-sign-task-study.md). The button at the top enlarges actual text to 200%; the save-error button demonstrates a synthetic failure state. Inputs survive panel/navigation changes for this browser session only.

## Owner-selected references

These are exact snapshots of the user's selected own-work prototypes, retained as design references. They are not independently approved product scope or additional implementations to ship.

| Reference | Used for | Original source in the local sites checkouts |
| --- | --- | --- |
| [DraftXSpace review-and-export](draftxspace-review-and-export.html) | Individual request workspace and review/action structure; Sign adds top-right View recent requests, which opens a full-width table | `draftxspace/docs/prototypes/package-ux-redesign.html` (gallery `sites-visual-12.html`) |
| [DraftXSpace balanced package](draftxspace-balanced-package.html) | Balanced field-addition and contextual-control language; Sign places a field before assigning its recipient | `draftxspace/docs/prototypes/package-ux-balanced.html` (gallery `sites-visual-13.html`) |
| [Accounting AI panel](accounting-ai-panel.html) | Shared visual language, collapsible columns and narrow rails, not AI functionality | `app-accounting/docs/prototypes/ai-panel.html` (gallery `sites-visual-15.html`) |

All three were copied unchanged from the local gallery snapshots the owner explicitly selected. Provenance is the existing first-party project prototype, not another vendor's product. No fonts, external assets, new dependencies or upstream implementation were imported. Relative original paths above are historical provenance, not runtime dependencies. The HTML files contain their original demo copy and behavior; the repository standard and Sign baseline decide what transfers to LinchpinSign.

## Sign accessibility correction (2026-12-13)

The owner authorized bounded interaction corrections to Sign v2 after adversarial review. The original approved visual foundation remains the reference; its initial SHA-256 was `f925e0ddf31c448bdc043c0a3057123d45cec002e1fdc039d054c12e746a0a6b`. The current artifact adds an explicit keyboard page choice, retains recipient input nodes during editing, refreshes dependent recipient labels, and moves focus to a surviving recipient or Add recipient after removal. These corrections do not add production capabilities or qualify native behavior. The three owner-selected supporting snapshots remain unchanged.

`investigations/shared-ui/verify_prototype.py` verifies the corrected keyboard paths in the offline artifact. Its narrow capture is diagnostic only: resizing with both columns expanded still produces overlapping panels. Narrow prototype conformance remains unverified; production must follow the native workspace standard rather than copy that behavior.

## Snapshot integrity

| File | SHA-256 |
| --- | --- |
| `linchpin-sign-full-task.html` | `bf5681c492fcb9e58450081c14a9eaaa0d75639e8f9a44a18daa1be974fcd1a8` |
| `draftxspace-unified-workspace.html` | `57232ac0cd83a481d41e9536629a95f5c89b6f3364ac897ea1585cba4a45db13` |
| `linchpin-sign-workspace-v2.html` | `abb4acc58b4e93f8e22e0183e32a9f5af8e10468da7b503a44d026e6d5998b0b` |
| `draftxspace-review-and-export.html` | `f3e722d0987b7fa087111a63c4c4c9cecd218f3c60eb9db2a329597c636b1664` |
| `draftxspace-balanced-package.html` | `f18b9c86bcf9047799d6ae7ffbd997f87a568d9e43d345371bb6aa790a5a9264` |
| `accounting-ai-panel.html` | `f1b9bc2d73a509c4a0cb015ff35d85adc5cfbacaba3a3c86de0c3f9e3eee3c71` |

The read-only snapshots intentionally retain HTML/JavaScript to make the approved interactions reviewable offline. They are documentation-only exceptions to the Rust-only application preference, not a decision to add a JavaScript app, webview, AI assistant or multi-document signing package. Copy the design intent into native, themed, accessible components through separately reviewed implementation work.
