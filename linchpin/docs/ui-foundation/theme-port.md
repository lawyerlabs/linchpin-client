# Linchpin theme port: stage 2

**Status:** the Unified-based phase 2 theme/sample gate is complete, with the limits below. The original Sign-derived theme was committed as `a4d119ab4`; adversarial review reopened its evidence gate. The owner then selected the Unified drafting workspace and authorized completing phase 2 against it. Sign product adoption and composition remain stages 3–4; this record does not claim their completion or owner visual acceptance.

## Reference and implementation

The exact first-party reference is [Unified drafting workspace](../../plans/prototypes/archive/draftxspace-unified-workspace.html), SHA-256 `57232ac0cd83a481d41e9536629a95f5c89b6f3364ac897ea1585cba4a45db13`. Its rendered CSS measurements and browser accessibility tree are recorded under `<scratch>/linchpin-theme-correction/reference-alignment/`.

- `apps/sign/assets/linchpin-theme.json` maps Unified's semantic OKLCH inputs to native sRGB pins: navy `#16324d`, ink `#07090e`, secondary text `#565e69`, panel `#f8f9fa`, surround `#f0f3f5`, dividers `#caced3` and focus `#115a8b`. Existing authored dark/high-contrast adaptations remain. Meaningful control edges retain the stronger `#73808e` for contrast.
- `linchpin-sizes.json` now supplies 16/24 body type, 4-point button/input corners, 12-point regular insets and 56-point pane headers. `WorkspaceMetrics` uses 288/320-point columns and 48-point rails. Native standard control targets are 44 points so larger text fits comfortably; compact button variants retain their own fitting native metrics.
- `LinchpinTheme::root_env(ctx)` follows the installed system reader for mode, contrast and motion. The pinned embedded runtime exposes system text scaling without applying it; the theme now applies that factor through Craft's interface-scale setting. This enlarges controls with text and multiplies native DPI rather than replacing it. No document zoom is changed.
- The retained-egui adapter maps surfaces, ink, type, spacing, corners and focus, stops animations/scrolling for reduced/off motion and restores them for full motion. Existing Craft Inter regular/semibold definitions are reused. No font file, dependency, revision move, fork or new UI crate was added.

## Native specimens and intentional adaptations

`theme_sample` covers action variants, fields, notices, retained egui input, focus, text selection and announcements. It is scrollable, reveals focus on entry/viewport changes, and permits deliberate manual scrolling without continually snapping back to a focused control.

`workspace_sample` demonstrates the selected pane arrangement with matching icon-only strips, contextual headers, stateful sample fields, collapse/expand, narrow recovery and actual keyboard focus. Its destinations are working specimen views; it opens no document and performs no save, upload, provider, AI or package operation.

The inspected pinned `Tab`/`TabStrip` APIs do not expose independent icon-only label suppression. The specimen directly consumes Craft `Segmented` with icon entries: named native radio groups, one Tab stop per group, arrow/Home/End focus and Enter/Space activation. Checked state is exposed as `toggled`, independently of focus. A theme-coloured underline reinforces selection; native selection fill accompanies it. This is an explicit native adaptation rather than a local widget toolkit or a claim of identical HTML tab semantics. Tooltips and names are preserved on both sides. Production app membership remains product-specific.

The centre is a labelled specimen surface with no document open. It does not draw simulated paper or establish PDF rendering. Sign retains its exact metadata-only preview wording when adopted.

## Verification

Current evidence root: `<scratch>/linchpin-theme-correction/unified-phase2/`.

- `controls/`: five appearances—light/dark, standard/high contrast and actual native 2x. Each checks real Tab/Shift+Tab/Enter, disabled state, exposed names, live action announcement, editing and selection in both Craft and retained-egui fields. Four ordinary-scale runs also check focused-input visibility at 700x400 and manual scrolling with unchanged focus.
- `workspace/`: the same five appearances check both named icon groups, real arrow/Home/End activation, checked state including unchecked peers, field input, hidden-body exclusion, rail focus and retained input. Ordinary-scale runs additionally check narrow resize and keyboard expansion; each capture includes finalized AccessKit JSON.
- `system/`: eight checks change actual GNOME settings through an isolated D-Bus/dconf/GTK portal session. The running sample follows light → dark, high contrast, reduced motion, 1.5x desktop text scaling and restoration without restart. The large-text focused input is checked inside the actual logical viewport. No user desktop setting is changed.
- Focused theme contrast/geometry/motion tests pass. The current Sign working-tree suite passes (5 unit + 19 integration tests, including pending stage 3 UI work); this is not a claim that those pending changes are in the phase 2 commit. Native examples build; all-target clippy with `-D warnings`, formatting, layers (22 crates), root/imported-PDF asset checks and Sign-library WASM compilation pass.
- The evidence helper captures finalized AccessKit output, including roles, names, hidden state, checked/selected state, focus and live announcements. Atomic file replacement prevents readers observing partial JSON. Scale checks wait for the native viewport to settle rather than trusting a startup frame.

Commands/scripts: `verify_theme.py`, `verify_workspace.py` and `verify_theme_system.py` under `investigations/shared-ui/`; `cargo test -p linchpin-sign --locked`; `cargo clippy -p linchpin-sign --all-targets -- -D warnings`; `cargo fmt --all --check`; `cargo xtask layers`; `cargo xtask assets`; `cargo check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`. The full workspace WASM sweep was not completed in this correction; the affected Sign library was checked directly.

## Critique and limits

[Impeccable native critique](unified-phase2-review.md): **32/40 (Good)** for the phase 2 specimen. The previous 25/40 assessed Sign's unfinished product UI, so these scores are not a like-for-like trend. Remaining refinements concern icon learnability, a combined gallery and concise demonstration copy; none blocks this bounded gate.

Independent read-only review found no blocking specimen defect after correction. Native Linux captures and finalized trees do not establish screen-reader delivery or Windows/macOS adapter qualification. Inter, stronger boundaries, native control targets and radio-group navigation are documented adaptations. The theme architecture is retained; no Sign persistence/locking, imported PDF ownership or service behavior changed. Actual Sign/PDF visual adoption and owner acceptance remain separate gates.
