# Native Sign adversarial review and polish

Scope: accepted full Sign task foundation, reviewed against `linchpin-sign-full-task.html`, the unified workspace layout and Sign v2 journey/safety requirements. Independent Standards and Spec reviewers inspected native screenshots with finalized accessibility trees. Production remains native Rust.

## Standards findings

Two P2 findings were confirmed and corrected: a height-only resize could obscure retained keyboard focus beneath Review, and collapsing Request status announced Field tools. The focus bridge now reveals on focus entry or body-clip geometry change, once; manual scrolling remains possible. One destination-aware message mapping serves pane and rail toggles.

Independent rerun: `<scratch>/linchpin-theme-correction/native-standards-review-fixed/native-run/`. At 720×500, Destination remains focused and entirely above Review. Eight subsequent native wheel events move it away without snapback after 800ms. Request status collapse announces its actual destination and restores real rail focus. No remaining blocker was found in those fixes; platform/screen-reader qualification remains separate.

## Spec findings

Two initial P2 findings were confirmed: the same retained-focus defect, and saved drafts showing fresh empty recipient/field counts before explicit Resume. Pending drafts now show a concise Resume notice in Request, Field tools and Request status instead of misleading empty summaries; the model is not deserialized early. After Resume, the actual saved count appears.

Independent saved-state evidence: `<scratch>/linchpin-theme-correction/native-fulltask-spec-status-verified/native-run/{status-before-resume,status-after-explicit-resume}.{png,json}`. The durable fixture contains one recipient; status withholds counts before Resume and shows one afterward. The short-height rerun also exposed a clipped Review footer at 400px. The request ScrollArea now permits a zero minimum body height so its default minimum cannot consume the reserved action space. The regression compares the full Review target height before/after resize.

## Visual polish and verification

Applications has themed inset spacing and the existing menu icon. Request status no longer repeats its pane heading. Save errors retain the detailed recovery notice and Retry save without an adjacent duplicate generic summary. Narrow mode omits the redundant workspace caption so the toolbar fits without consuming an extra row. No new assets or copied widgets.

Regression coverage extends the existing short-window keyboard test to height-only resize and preserved Review target size. A saved-state regression covers withheld counts, explicit Resume and the destination-specific transient live announcement. It samples at native-like frame intervals because the live status expires after 250ms; settled-frame queries miss that intentional transient state.

The pre-polish Impeccable critique was 29/40 (Good); this is not a new post-polish score. The earlier specimen score concerned a different target and is not comparable. This bounded correction closes confirmed findings rather than claiming complete product accessibility or owner visual acceptance.

Preserved invariants: `preparation.rs` and dependency pins unchanged; explicit Resume/Discard, immutable review/invalidation, failed-save close protection, Retry and safe Cancel remain model-owned. No upload, provider, AI, document handoff or real rendering added. Exact preview text remains: “Preview metadata only — PDF rendering is not available in this build”. Concurrent draft ownership (#133/#135/#136/#137) remains separate; #136 was open and unassigned at review time.

## Final evidence gate

Independent compact-window rerun: `<scratch>/linchpin-theme-correction/native-fulltask-spec-compact-verified/native-run/`. At 720×400, the paired screenshot fully paints Destination, its focus border and the complete Review button. AX reports Destination y253–297 and Review y327–361; Review retains its pre-resize 34px height. Subsequent manual scrolling remains stable after one second. This resolves the additional short-height finding; it does not claim arbitrary minimum heights.

Final Rust checks: five unit and 23 integration tests pass, all-target Sign clippy with warnings denied passes, formatting and diff checks pass, layering passes (22 crates), and affected Sign-library WASM compilation passes. Existing unused-patch warnings remain; no pin change was made. Assets pass (144 repository assets, 24 bundled by dependencies, 22 fetched at build time). Full-workspace WASM and Windows/macOS execution are not claimed.

Final fresh native matrix: `<scratch>/linchpin-theme-correction/native-polish-final-v2/` contains 16 passing host checks in each light/dark ordinary/2x-DPI case, plus 16 host and two settings/DPI checks at actual isolated 200% GNOME text scale. Screenshots are paired with finalized accessibility trees; the matrix exercises retained inputs, navigation/context, keyboard reveal and actual failed-save close protection/retry/Cancel. Earlier lifecycle/field evidence remains in `native-fulltask-final/`; those unchanged journeys were not redundantly rerun for this polish. Two Standards findings and three Spec findings (including the later footer discovery) are resolved within the exercised scope.
