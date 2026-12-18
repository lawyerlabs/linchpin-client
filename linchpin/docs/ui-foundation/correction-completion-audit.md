# Theme and workspace correction: completion audit

This audit covers the four-stage correction objective, not the earlier six-stage cross-consumer packaging plan.

| Gate | Current implementation and evidence |
| --- | --- |
| 1. Design inventory | `prototype-port-inventory.md` and `theme-port.md` map Unified surfaces, navy, type, spacing, radii, buttons and focus to pinned Craft APIs. The archived first-party Unified artifact is the layout reference; Sign v2 governs signing journey/safety. Gaps and native radio-strip adaptation are explicit. |
| 2. Native theme | `theme.rs` and theme/size assets configure Craft and retained egui controls. `theme-port.md` records five-mode control/workspace captures, contrast tests and eight isolated live system-preference checks for appearance, contrast, reduced motion and scaling. `unified-phase2-review.md` records the Impeccable specimen critique, 32/40, with no P0/P1. No dependency change. |
| 3. Sign adoption | `sign-theme-adoption.md`, actual `SignApp` installation, diagnostic disclosures and save-state tests. Current stage 4 lifecycle captures repeat light/dark preparation, explicit resume and actual failed-save recovery. Ready and Saved states are distinct; hashes/paths remain expandable. |
| 4. Composition | `sign-composition-map.md`, current UI and journey regression place recipient/message/destination/review left and supported field tools/assignment right. Four native rail cases prove focus, retention and hidden-body exclusion; ordinary cases include narrow resizing. Matched 1440x1000 captures support the visual comparison. |

Current validation: 25 Sign tests; all-target clippy with `-D warnings`; formatting; layers; assets; affected Sign-library WASM; native light/dark lifecycle and four rail/scale cases. Commands, paths, adaptations and limits are recorded in the linked stage reports. These checks do not establish screen-reader interoperability on every platform or owner visual acceptance.

Safety audit: exact metadata-only warning preserved; Send unavailable; no upload/provider operation; preparation model unchanged in stages 3–4; no ownership/locking or PDF backend changes; dependencies unchanged. Concurrent-draft safety work remains separately scoped.
