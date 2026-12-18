# Approved workspace: native component map

Scope: implement the owner-approved Geist/Unified desktop composition for Sign and Admin. Visual authority is the current concept in the separate `docs/workspace-design-brief` worktree (`linchpin/plans/prototypes/current/linchpin-workspace-geist.html`); archive/design policy changes remain separate. Implementation base is `origin/linchpin-apps-dev` (updated to `da70a6d90` before the implementation commit), explicitly authorized by the owner because shared shell/Admin are absent from dev.

| Design responsibility | Existing owner/API | Implementation |
| --- | --- | --- |
| Surfaces, ink, type, spacing, radii, motion | `linchpin-theme`, pinned Craft theme tokens | Extend existing size configuration; no second token resolver. |
| Geist family and fallback | Craft font definitions/loader, committed `crates/linchpin-theme/fonts/` | Geist-Regular.ttf and Geist-SemiBold.ttf committed and embedded via `include_bytes!`; inserted at front of existing proportional/semibold stacks. Hashes verified by unit test against geist-fonts.json. No `CRAFT_FONTS_DIR` required; no Inter fallback. |
| Start/End placement and widths | `linchpin-workspace`, pinned egui Panel | Use native resizable panels and token-derived defaults, bounded by available room. Expose named keyboard width controls in layout settings. |
| Icon-only destination strips | Existing Craft `Segmented`, entries and icon catalogue | Reuse named choices, checked state and focus. No imported HTML widgets/icons. |
| Local document header and actions | Sign app plus shared `pane_header` | Move existing toolbar into centre; retain recovery notices and current document identity. No app-switch rail. |
| Sidebar identity and footer | Shared shell presentation helpers, app-owned content | Identity at Start; layout preferences accessible at its footer. No invented firm/search/account capabilities. |
| Remembered arrangement | Craft SettingsStore with app/task presentation values | Key by app and stable task type; widths in text-relative units, collapsed booleans. Craft owns paths, bounded reads, atomic writes, backups and concurrent merging; the shell validates finite dimensions and exposes non-blocking failure. Never store document, recipient or authentication data. |
| Focus, pane movement and narrow fallback | Existing app focus policy, shared stable pane scopes | Preserve body IDs, selected views, pending input and scroll; existing single-centre constrained fallback remains until an equally usable alternative is proven. Simultaneous side panes remain supported where they fit. |
| Model operations | Sign Preparation and Admin ServiceAvailability | No changes to save, review, authorization or service semantics. |

Native proof must cover both apps, light/dark and enlarged text, actual focus after resize/collapse, keyboard width controls, restart layout preferences, and Sign failed-save/retry/close protection. Keep exact unsupported preview text until real rendering exists. Historical browser paper is illustrative only.

No authenticated identity is exposed by either current consumer, so account controls are omitted. No speculative search or application switching is introduced. No generic docking framework, font repository publication, dependency pin, CI, provider or product persistence change is part of this scope.
