# Native full Sign task implementation

Authorized scope: port the accepted full-task foundation to native Rust Sign, with a local commit per stage. The HTML remains an offline reference. No document/persistence/locking or dependency change is included.

1. Separate existing Request, field and primary body presentation from top-level placement. Behavior-preserving extraction; keep model and safety call paths intact.
2. Add the collapsed application rail and retained navigation view, one shared contextual pane for Field tools/Request status, and persistent save/recovery controls. Docs/PDF destinations stay disabled and truthful.
3. At constrained width or enlarged text, let one supporting body replace the primary surface. Preserve input, destination selection, real focus and a route back. Recovery/confirmation controls stay available independently of task visibility.
4. Verify native light/dark captures with finalized accessibility trees, keyboard navigation and scaled/narrow state; repeat actual save/reopen/failure/retry protection. Record limitations and commit evidence.

Invariants: `preparation.rs` remains unchanged; hiding/navigation never closes or discards the document; explicit Resume/Discard remains required; unsupported/failed saves retain close protection; retry and safe Cancel remain reachable; review invalidation and immutable snapshots remain model-owned. Preserve exactly: “Preview metadata only — PDF rendering is not available in this build”. No upload/provider/AI or real cross-app handoff.

Stage 1 extracts presentation bodies within `SignApp`; it adds no trait, shared crate, host service or document owner. Existing focused regressions qualify the unchanged behavior before the next stage.

Stage 1 committed as `f5aa29214`: 25 tests, all-target clippy, formatting and layers passed. Stage 2 retains task state behind application navigation, exposes real local status in the shared contextual pane, and keeps save/retry and Resume/Discard above the task. A new integration regression checks retained input, unavailable app destinations, contextual replacement and real failed-save recovery while navigation is open. All 26 tests and all-target clippy pass. Native light/dark lifecycle and tooltip captures at `/mnt/sata/linchpin-theme-correction/native-fulltask-stage2/` repeat actual save, reopen, failed-save close protection and retry; screenshots and finalized trees were inspected. Narrow replacement is the next stage, not claimed by this intermediate commit.

Stage 3 ports the accepted constrained-space policy. Width fitting includes both persistent rails and a text-relative minimum primary width. Collapsed Request uses its header control; contextual destinations use the persistent End rail. In constrained space, one supporting body occupies the primary region, with Return to document restoring the exact metadata-only surface. Layout fitting runs before header drawing so resize focus restoration occurs in the same frame. A blocked document/window close now focuses the visible Retry save action; no persistence or ownership rule changes.

All 26 tests, formatting, all-target clippy and affected Sign-library WASM compilation pass. The rail regression additionally proves that the replacement body widens the input relative to the desktop pane, hides the metadata surface, restores it on return and moves real focus. `/mnt/sata/linchpin-theme-correction/native-fulltask-stage3-final/{light-1,dark-1,light-2,dark-2}/native-run/` contains paired native screenshots/finalized trees and 13 passing checks per case. Ordinary cases resize from desktop to 640 logical points; 2x-DPI cases start at 720 logical points. DPI evidence is distinct from the final OS text-scale check. Final field/reopen checks and actual 200% text scaling are stage 4.

## Final evidence gate

The actual 200% desktop-text check exposed an off-screen Destination note below the fixed Review footer. The final correction bridges both egui focus and Craft's text-part focus into the host ScrollArea once on focus entry; it does not continuously override manual scrolling. A short-viewport keyboard regression checks Destination note and reverse navigation to the Craft recipient input against the strip and footer bounds. Application navigation is disabled during explicit draft-choice and close-confirmation states. Request's expanded state reflects actual visibility and its header can return directly from navigation without closing the retained Request pane.

Final sources of evidence are under `/mnt/sata/linchpin-theme-correction/native-fulltask-final/`:

- `system/`: a private D-Bus/dconf/GTK portal session changes real GNOME text scaling to 2.0 with native display DPI held at 1.0. The running Sign app records both values and executes keyboard reveal, navigation, context replacement and actual failed-save protection/retry. No user desktop preference changes.
- `host/`: light/dark at ordinary and 2x native DPI, including 640-point constrained replacement and 720-point enlarged cases, retained input, actual filesystem save failure during navigation, protected document/window close, Retry save focus and safe Cancel.
- `fields/`: existing native field-kind retention, creation-before-assignment, correct new-row focus, keyboard assignment without changing the older field, collapsed-body exclusion and narrow retention.
- `lifecycle/`: explicit focused Resume after saved reopen, actual failed save, document/window close protection, durable retry, safe Cancel and explicit draft deletion/close. Tooltip captures retain their finalized accessibility trees.

Current Rust regressions include five unit and 22 integration tests. Final checks cover formatting, all-target clippy with warnings denied, layering (22 crates), assets and affected Sign-library WASM compilation. Full-workspace WASM and Windows/macOS screen-reader interoperability are not claimed. The Linux screenshots/AccessKit trees are evidence for the exercised states, not owner visual acceptance or arbitrary viewport sizes.

The preparation model, dependency pins and imported PDF sources have no port diff. No upload/provider/AI operation or cross-app document handoff is added. Concurrent draft locking remains separately scoped. Native code consumes existing Craft components/theme tokens; no shared crate, trait-based host framework or copied widget toolkit is introduced.

Final run results: `host/` passes 16 checks in each of four cases; `fields/` passes 14 per ordinary-scale case and 12 per 2x case; `lifecycle/` passes seven preparation/tooltip and six recovery checks in each appearance. `system/` passes the same 16 host checks plus two independent settings/DPI checks. All 14 report files were inspected for passing results. Final captures show Destination note fully above Review at actual 200% text scale, Retry save focused after blocked close in navigation, and the newly created field's assignment focused independently of the older field. The native keyboard driver waits for rendered recovery controls after header changes and holds injected keys for a native pass before release; these readiness changes do not bypass application assertions.

| Accepted requirement | Native owner / proof |
| --- | --- |
| Full Sign task, collapsed global navigation | `SignApp` application rail/navigation view; pending input retained through both Return to Sign and the Request header route. No actual Docs/PDF switching claimed. |
| Contextual panes share available space | One End pane switches between existing Field tools and model-derived Request status; inactive editing controls leave the accessibility tree. Field-view selection is retained. |
| Constrained and enlarged task layout | The body replaces the primary surface at constrained width; Return to document restores truthful metadata and visible focus. Both display-DPI and actual desktop-text scaling are separately recorded. |
| Preserve safety | No preparation-model or pin diff; explicit Resume/Discard, model-owned snapshots/invalidation and actual failed-save protection/retry still pass. Recovery and safe confirmation remain above task visibility changes. |
| Native implementation and staged commits | `f5aa29214` presentation separation; `4b3128dcd` rails/navigation/context; `45826071d` constrained replacement; final verification commit adds the focus bridge, recovery-navigation guard, short-viewport regression and system-scale evidence. |
